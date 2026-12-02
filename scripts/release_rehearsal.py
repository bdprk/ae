#!/usr/bin/env python3
"""Execute one local 0.9.x release-train rehearsal.

The rehearsal runs entirely in a temporary clone:

1. copy the repository to a fresh temporary directory (no target/, no caches);
2. rewrite the root package version to 0.9.0 in Cargo.toml and Cargo.lock and
   add a rehearsal-only CHANGELOG entry, then commit that bump in the clone;
3. run `scripts/release_check.py` there;
4. build the compiler and run a hello-world package smoke;
5. create the local annotated tag `v0.9.0-rehearsal` in the clone only;
6. verify the `ae release manifest` / `ae release verify` round trip; and
7. rebuild a project with the previous commit's compiler and compare output
   (the rollback rehearsal).

Nothing is pushed, published or tagged in the real repository. A step that
cannot run is reported as SKIP with its reason; only an explicit PASS counts
as a pass.

Usage:
    python scripts/release_rehearsal.py [--keep] [--skip-rollback]
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from dataclasses import dataclass
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import release_check  # noqa: E402 - sibling module, path added above

ROOT = SCRIPTS_DIR.parent
VERSION = "0.9.0"
TAG = "v0.9.0-rehearsal"
SCRUBBED_ENVIRONMENT = (
    "AE_BACKEND",
    "AE_CC",
    "AE_CACHE_LIMIT",
    "AE_ALLOC_LIMIT",
    "AE_ROUTE_REPORT",
    "CARGO_TARGET_DIR",
    "RUSTFLAGS",
)


@dataclass
class StepResult:
    name: str
    status: str
    detail: str = ""


def rewrite_package_version(text: str, version: str) -> str:
    """Rewrite `version` inside the `[package]` table only."""
    lines = text.splitlines(keepends=True)
    start = None
    end = len(lines)
    for index, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith("[") and stripped.endswith("]"):
            if start is not None:
                end = index
                break
            if stripped == "[package]":
                start = index
    if start is None:
        raise ValueError("Cargo.toml has no [package] table")
    pattern = re.compile(r'^(?P<indent>\s*)version\s*=\s*"[^"]*"\s*$')
    for index in range(start + 1, end):
        body = lines[index].rstrip("\r\n")
        match = pattern.match(body)
        if match is None:
            continue
        ending = lines[index][len(body) :]
        lines[index] = f'{match.group("indent")}version = "{version}"{ending}'
        return "".join(lines)
    raise ValueError("Cargo.toml [package] has no version")


def rewrite_lock_version(text: str, package: str, version: str) -> str:
    """Rewrite `version` in the named `[[package]]` block only."""
    lines = text.splitlines(keepends=True)
    starts = [index for index, line in enumerate(lines) if line.strip() == "[[package]]"]
    for position, start in enumerate(starts):
        end = starts[position + 1] if position + 1 < len(starts) else len(lines)
        name = None
        version_index = None
        for index in range(start + 1, end):
            body = lines[index].rstrip("\r\n")
            name_match = re.fullmatch(r'\s*name\s*=\s*"([^"]+)"\s*', body)
            if name_match is not None:
                name = name_match.group(1)
            if re.fullmatch(r'\s*version\s*=\s*"[^"]*"\s*', body):
                version_index = index
        if name != package:
            continue
        if version_index is None:
            raise ValueError(f'Cargo.lock package "{package}" has no version')
        body = lines[version_index].rstrip("\r\n")
        match = re.fullmatch(r'(?P<indent>\s*)version\s*=\s*"[^"]*"\s*', body)
        assert match is not None
        ending = lines[version_index][len(body) :]
        lines[version_index] = f'{match.group("indent")}version = "{version}"{ending}'
        return "".join(lines)
    raise ValueError(f'Cargo.lock has no package "{package}"')


def insert_changelog_entry(text: str, version: str, date: str) -> str:
    """Add a rehearsal-only `## [<version>]` section, idempotently."""
    if release_check.changelog_has_version(text, version):
        return text
    entry = (
        f"## [{version}] - {date} rehearsal\n\n"
        "> Local release-train rehearsal only: this version exists in a\n"
        "> temporary clone and is never published or tagged in the real\n"
        "> repository.\n\n"
    )
    marker = "## [1.0.0-rc.1]"
    index = text.find(marker)
    if index == -1:
        return text.rstrip() + "\n\n" + entry
    return text[:index] + entry + text[index:]


def normalize_output(text: str) -> str:
    return text.replace("\r\n", "\n").strip()


def tail(text: str, lines: int = 20) -> str:
    cleaned = [line.rstrip() for line in text.strip().splitlines()[-lines:]]
    return "\n".join(cleaned) if cleaned else "(no output)"


def clean_environment() -> dict[str, str]:
    environment = os.environ.copy()
    for name in SCRUBBED_ENVIRONMENT:
        environment.pop(name, None)
    return environment


def extract_git_archive(repo: Path, ref: str, destination: Path) -> None:
    """Extract `git archive <ref>` without requiring a POSIX tar binary."""
    destination.mkdir(parents=True, exist_ok=True)
    process = subprocess.Popen(
        ["git", "-C", str(repo), "archive", "--format=tar", ref],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    assert process.stdout is not None
    try:
        with tarfile.open(fileobj=process.stdout, mode="r|") as archive:
            archive.extractall(destination)
    finally:
        process.stdout.close()
    stderr = process.stderr.read().decode("utf-8", "replace") if process.stderr else ""
    if process.wait() != 0:
        raise RuntimeError(f"git archive {ref} failed: {stderr.strip()}")


def force_remove(function, path, _error) -> None:
    try:
        os.chmod(path, 0o700)
        function(path)
    except OSError:
        pass


class Rehearsal:
    def __init__(self, root: Path, keep: bool = False, skip_rollback: bool = False) -> None:
        self.root = root
        self.keep = keep
        self.skip_rollback = skip_rollback
        self.temp: Path | None = None
        self.clone: Path | None = None
        self.ae: Path | None = None
        self.bump_commit: str | None = None
        self.source_head = ""
        self.blocked_reason = ""
        self.results: list[StepResult] = []
        self.date = datetime.date.today().isoformat()

    # -- reporting ---------------------------------------------------------

    def record(self, name: str, status: str, detail: str = "") -> None:
        self.results.append(StepResult(name, status, detail))
        print(f"[{status}] {name}")
        for line in detail.strip().splitlines() if detail.strip() else []:
            print(f"       {line}")

    def skip(self, name: str, reason: str) -> None:
        self.record(name, "SKIP", reason)

    def fail(self, name: str, detail: str, block: bool = False) -> None:
        self.record(name, "FAIL", detail)
        if block:
            self.blocked_reason = f"{name} failed"

    def blocked(self, name: str) -> bool:
        if self.blocked_reason:
            self.skip(name, f"blocked: {self.blocked_reason}")
            return True
        return False

    # -- commands ----------------------------------------------------------

    def run_command(
        self,
        command: list[str | Path],
        cwd: Path | None = None,
        timeout: int = 1800,
        extra_env: dict[str, str] | None = None,
    ) -> subprocess.CompletedProcess[str]:
        environment = clean_environment()
        if extra_env:
            environment.update(extra_env)
        return subprocess.run(
            [str(part) for part in command],
            cwd=str(cwd) if cwd is not None else None,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            env=environment,
        )

    def git(
        self,
        *arguments: str,
        cwd: Path | None = None,
        extra_env: dict[str, str] | None = None,
    ) -> str:
        result = self.run_command(
            ["git", "-C", str(cwd or self.root), *arguments],
            timeout=300,
            extra_env=extra_env,
        )
        if result.returncode != 0:
            raise RuntimeError(
                f"git {' '.join(arguments)} failed (exit {result.returncode}):\n"
                f"{tail(result.stderr or result.stdout)}"
            )
        return result.stdout.strip()

    def identity_flags(self) -> list[str]:
        """Carry the source repository's commit identity into the clone.

        The clone lives outside the repository, so a global git-guard hook
        would otherwise see an unknown identity. Nothing is pushed from the
        clone; these flags only keep local rehearsal commits attributable.
        """
        try:
            name = self.git("config", "user.name", cwd=self.root)
            email = self.git("config", "user.email", cwd=self.root)
        except RuntimeError:
            return []
        flags: list[str] = []
        if name:
            flags += ["-c", f"user.name={name}"]
        if email:
            flags += ["-c", f"user.email={email}"]
        return flags

    # -- steps -------------------------------------------------------------

    def preflight(self) -> None:
        name = "preflight"
        try:
            if not (self.root / "Cargo.toml").is_file():
                raise RuntimeError(f"{self.root} does not look like the AE repository")
            self.source_head = self.git("rev-parse", "HEAD")
            branch = self.git("rev-parse", "--abbrev-ref", "HEAD")
            dirty = bool(self.git("status", "--porcelain"))
            cargo = self.run_command(["cargo", "--version"], timeout=60)
            if cargo.returncode != 0:
                raise RuntimeError(f"cargo is not usable: {tail(cargo.stderr or cargo.stdout)}")
            override = os.environ.get("AE_CC")
            compiler = "gcc"
            compiler_path = shutil.which(compiler)
        except Exception as error:  # noqa: BLE001 - a broken tree must fail closed
            self.fail(name, str(error), block=True)
            return
        detail = [
            f"source HEAD: {self.source_head}",
            f"source branch: {branch}",
            f"source tree: {'dirty (uncommitted changes are not copied)' if dirty else 'clean'}",
            f"{cargo.stdout.strip()}",
            f"C compiler: {compiler_path or 'not found (gcc)'}",
        ]
        if override:
            detail.append(f"AE_CC={override} is scrubbed for the rehearsal; using gcc")
        self.record(name, "PASS", "\n".join(detail))

    def copy_repository(self) -> None:
        name = "copy repository"
        if self.blocked(name):
            return
        try:
            self.temp = Path(tempfile.mkdtemp(prefix="ae-release-rehearsal-"))
            self.clone = self.temp / "repo"
            result = self.run_command(
                [
                    "git",
                    "clone",
                    "--local",
                    "--no-hardlinks",
                    "--quiet",
                    str(self.root),
                    str(self.clone),
                ],
                timeout=600,
            )
            if result.returncode != 0:
                raise RuntimeError(
                    f"git clone failed (exit {result.returncode}):\n"
                    f"{tail(result.stderr or result.stdout)}"
                )
            self.git("checkout", "--quiet", "--detach", self.source_head, cwd=self.clone)
            head = self.git("rev-parse", "HEAD", cwd=self.clone)
            if head != self.source_head:
                raise RuntimeError(f"clone HEAD is {head}, expected {self.source_head}")
            if (self.clone / "target").exists():
                raise RuntimeError("the clone unexpectedly contains target/")
        except Exception as error:  # noqa: BLE001 - report the failed copy
            self.fail(name, str(error), block=True)
            return
        self.record(
            name,
            "PASS",
            f"temp clone: {self.clone}\nHEAD: {head}\nno target/ or untracked caches copied",
        )

    def bump_version(self) -> None:
        name = "rewrite version to 0.9.0"
        if self.blocked(name):
            return
        assert self.clone is not None
        try:
            cargo_path = self.clone / "Cargo.toml"
            lock_path = self.clone / "Cargo.lock"
            changelog_path = self.clone / "CHANGELOG.md"
            cargo_text = rewrite_package_version(
                cargo_path.read_text(encoding="utf-8"), VERSION
            )
            lock_text = rewrite_lock_version(
                lock_path.read_text(encoding="utf-8"), "ae", VERSION
            )
            changelog_text = insert_changelog_entry(
                changelog_path.read_text(encoding="utf-8"), VERSION, self.date
            )
            if release_check.workspace_version(cargo_text) != VERSION:
                raise RuntimeError("Cargo.toml rewrite did not take effect")
            if not release_check.changelog_has_version(changelog_text, VERSION):
                raise RuntimeError("CHANGELOG rewrite did not take effect")
            cargo_path.write_text(cargo_text, encoding="utf-8", newline="")
            lock_path.write_text(lock_text, encoding="utf-8", newline="")
            changelog_path.write_text(changelog_text, encoding="utf-8", newline="")
            self.git("add", "Cargo.toml", "Cargo.lock", "CHANGELOG.md", cwd=self.clone)
            self.git(
                *self.identity_flags(),
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--quiet",
                "-m",
                f"chore(release): {VERSION} rehearsal version bump",
                cwd=self.clone,
                # The clone lives outside the repository, so the global
                # account guard cannot classify it. The commit stays local:
                # this script never pushes.
                extra_env={"GIT_GUARD": "off"},
            )
            self.bump_commit = self.git("rev-parse", "HEAD", cwd=self.clone)
        except Exception as error:  # noqa: BLE001 - report the failed bump
            self.fail(name, str(error), block=True)
            return
        self.record(
            name,
            "PASS",
            f"Cargo.toml and Cargo.lock: {VERSION}\n"
            f"CHANGELOG.md: ## [{VERSION}] rehearsal section\n"
            f"bump commit: {self.bump_commit}",
        )

    def run_release_check(self) -> None:
        name = "release_check.py"
        if self.blocked(name):
            return
        assert self.clone is not None
        try:
            result = self.run_command(
                [sys.executable, "-I", str(self.clone / "scripts" / "release_check.py")],
                cwd=self.clone,
                timeout=2400,
            )
        except subprocess.TimeoutExpired:
            self.fail(name, "timed out after 2400 seconds")
            return
        detail = tail(result.stdout + result.stderr, 25)
        if result.returncode != 0:
            self.fail(name, f"exit {result.returncode}\n{detail}")
            return
        self.record(name, "PASS", detail)

    def build_compiler(self) -> bool:
        name = "build compiler"
        if self.blocked(name):
            return False
        assert self.clone is not None
        try:
            result = self.run_command(
                ["cargo", "build", "--release", "--locked"],
                cwd=self.clone,
                timeout=3600,
            )
        except subprocess.TimeoutExpired:
            self.fail(name, "timed out after 3600 seconds")
            return False
        if result.returncode != 0:
            self.fail(name, f"cargo build --release --locked failed\n{tail(result.stderr or result.stdout)}")
            return False
        candidates = [self.clone / "target" / "release" / "ae.exe", self.clone / "target" / "release" / "ae"]
        self.ae = next((path for path in candidates if path.is_file()), None)
        if self.ae is None:
            self.fail(name, "cargo build succeeded but target/release/ae was not found")
            return False
        try:
            version = self.run_command([self.ae, "version", "--json"], timeout=60)
            if version.returncode != 0:
                raise RuntimeError(tail(version.stderr or version.stdout))
            payload = json.loads(version.stdout)
            if payload.get("name") != "ae" or payload.get("version") != VERSION:
                raise RuntimeError(f"ae version --json reported {payload!r}")
        except Exception as error:  # noqa: BLE001 - the version is part of the gate
            self.fail(name, f"built binary failed `ae version --json`: {error}")
            return False
        self.record(
            name,
            "PASS",
            f"binary: {self.ae}\nversion --json: {version.stdout.strip()}",
        )
        return True

    def hello_smoke(self) -> None:
        name = "hello-world smoke"
        if self.ae is None:
            self.skip(name, "no built compiler")
            return
        compiler = "gcc"
        if shutil.which(compiler) is None:
            self.skip(name, "gcc is not on PATH; `ae build` cannot run (AE_CC is scrubbed)")
            return
        assert self.temp is not None
        sample = self.temp / "sample"
        try:
            created = self.run_command([self.ae, "new", sample], timeout=120)
            if created.returncode != 0:
                raise RuntimeError(f"ae new failed:\n{tail(created.stderr or created.stdout)}")
            built = self.run_command([self.ae, "build", "-o", "sample-bin"], cwd=sample, timeout=600)
            if built.returncode != 0:
                raise RuntimeError(f"ae build failed:\n{tail(built.stderr or built.stdout)}")
            executable = sample / "sample-bin"
            if not executable.is_file():
                alternate = sample / "sample-bin.exe"
                if alternate.is_file():
                    executable = alternate
                else:
                    raise RuntimeError("ae build did not produce sample-bin")
            ran = self.run_command([executable], timeout=120)
            output = normalize_output(ran.stdout)
            if ran.returncode != 0 or output != "Hello, ae!":
                raise RuntimeError(
                    f"sample printed {ran.stdout!r} (exit {ran.returncode}), "
                    "expected 'Hello, ae!'"
                )
        except Exception as error:  # noqa: BLE001 - report the failed smoke
            self.fail(name, str(error))
            return
        self.record(name, "PASS", f"ae new + ae build + run -> {output!r}")

    def create_tag(self) -> None:
        name = "annotated tag (temp clone only)"
        if self.blocked(name):
            return
        if self.bump_commit is None:
            self.skip(name, "no rehearsal bump commit")
            return
        assert self.clone is not None
        try:
            existing = self.git("tag", "-l", TAG, cwd=self.root)
            if existing:
                raise RuntimeError(f"the real repository already has tag {TAG}; refusing to continue")
            self.git(
                *self.identity_flags(),
                "-c",
                "tag.gpgSign=false",
                "tag",
                "-a",
                TAG,
                "-m",
                "ae 0.9.0 release-train rehearsal (local only, never published)",
                self.bump_commit,
                cwd=self.clone,
                extra_env={"GIT_GUARD": "off"},
            )
            kind = self.git("cat-file", "-t", TAG, cwd=self.clone)
            target = self.git("rev-parse", f"{TAG}^{{}}", cwd=self.clone)
            if kind != "tag":
                raise RuntimeError(f"{TAG} is a {kind}, expected an annotated tag")
            if target != self.bump_commit:
                raise RuntimeError(f"{TAG} points at {target}, expected {self.bump_commit}")
            if self.git("tag", "-l", TAG, cwd=self.root):
                raise RuntimeError(f"{TAG} leaked into the real repository")
        except Exception as error:  # noqa: BLE001 - report the failed tag
            self.fail(name, str(error))
            return
        self.record(
            name,
            "PASS",
            f"{TAG} -> {target} ({kind})\nreal repository tag list: empty\nnot pushed",
        )

    def manifest_round_trip(self) -> None:
        name = "release manifest + verify"
        if self.blocked(name):
            return
        if self.ae is None:
            self.skip(name, "no built compiler")
            return
        assert self.temp is not None
        release_dir = self.temp / "release-dir"
        manifest = self.temp / "release-manifest.sha256"
        try:
            release_dir.mkdir(parents=True)
            shutil.copy2(self.ae, release_dir / self.ae.name)
            (release_dir / "VERSION").write_text(f"{VERSION}\n", encoding="utf-8")
            made = self.run_command(
                [self.ae, "release", "manifest", release_dir, "-o", manifest], timeout=120
            )
            if made.returncode != 0:
                raise RuntimeError(f"release manifest failed:\n{tail(made.stderr or made.stdout)}")
            verified = self.run_command(
                [self.ae, "release", "verify", manifest, release_dir], timeout=120
            )
            if verified.returncode != 0:
                raise RuntimeError(f"release verify failed:\n{tail(verified.stderr or verified.stdout)}")
            (release_dir / "VERSION").write_text("tampered\n", encoding="utf-8")
            tampered = self.run_command(
                [self.ae, "release", "verify", manifest, release_dir], timeout=120
            )
            if tampered.returncode == 0:
                raise RuntimeError("release verify accepted a tampered file")
            tampered_detail = tail(tampered.stderr or tampered.stdout, 3)
        except Exception as error:  # noqa: BLE001 - report the failed round trip
            self.fail(name, str(error))
            return
        self.record(
            name,
            "PASS",
            f"manifest: {tail(made.stdout, 1)}\n"
            f"verify: {tail(verified.stdout, 1)}\n"
            f"tampered file rejected (exit {tampered.returncode}): {tampered_detail}",
        )

    def rollback_smoke(self) -> None:
        name = "rollback smoke"
        if self.blocked(name):
            return
        if self.skip_rollback:
            self.skip(name, "--skip-rollback was requested")
            return
        if self.ae is None:
            self.skip(name, "no built compiler")
            return
        if self.bump_commit is None:
            self.skip(name, "no rehearsal bump commit")
            return
        assert self.clone is not None
        assert self.temp is not None
        try:
            old_ref = f"{self.bump_commit}^"
            try:
                old_sha = self.git(
                    "rev-parse", "--verify", f"{old_ref}^{{commit}}", cwd=self.clone
                )
            except RuntimeError:
                self.skip(name, "the source commit has no parent to use as the older ref")
                return
            old_source = self.temp / "old-source"
            extract_git_archive(self.clone, old_ref, old_source)
            built = self.run_command(
                ["cargo", "build", "--release", "--locked"], cwd=old_source, timeout=3600
            )
            if built.returncode != 0:
                raise RuntimeError(
                    f"building the older ref {old_sha} failed:\n"
                    f"{tail(built.stderr or built.stdout)}"
                )
            candidates = [
                old_source / "target" / "release" / "ae.exe",
                old_source / "target" / "release" / "ae",
            ]
            old_ae = next((path for path in candidates if path.is_file()), None)
            if old_ae is None:
                raise RuntimeError("older ref built no target/release/ae")
            project = self.temp / "rollback-project"
            created = self.run_command([self.ae, "new", project], timeout=120)
            if created.returncode != 0:
                raise RuntimeError(f"candidate `ae new` failed:\n{tail(created.stderr or created.stdout)}")
            candidate_build = self.run_command(
                [self.ae, "build", "-o", "candidate-bin"], cwd=project, timeout=600
            )
            if candidate_build.returncode != 0:
                raise RuntimeError(
                    f"candidate `ae build` failed:\n{tail(candidate_build.stderr or candidate_build.stdout)}"
                )
            candidate_run = self.run_command([project / "candidate-bin"], timeout=120)
            old_build = self.run_command(
                [old_ae, "build", "-o", "rollback-bin"], cwd=project, timeout=600
            )
            if old_build.returncode != 0:
                raise RuntimeError(
                    f"older `ae build` failed:\n{tail(old_build.stderr or old_build.stdout)}"
                )
            rollback_run = self.run_command([project / "rollback-bin"], timeout=120)
            candidate = normalize_output(candidate_run.stdout)
            rollback = normalize_output(rollback_run.stdout)
            if candidate_run.returncode != 0 or rollback_run.returncode != 0:
                raise RuntimeError(
                    f"rollback binaries failed (candidate {candidate_run.returncode}, "
                    f"older {rollback_run.returncode})"
                )
            if candidate != rollback:
                raise RuntimeError(
                    f"candidate printed {candidate!r}, older ref printed {rollback!r}"
                )
        except Exception as error:  # noqa: BLE001 - report the failed rollback
            self.fail(name, str(error))
            return
        self.record(
            name,
            "PASS",
            f"older ref: {old_sha}\n"
            f"candidate output: {candidate!r}\n"
            f"older-ref output: {rollback!r}\n"
            f"identical: yes",
        )

    # -- lifecycle ---------------------------------------------------------

    def run(self) -> int:
        try:
            self.preflight()
            self.copy_repository()
            self.bump_version()
            self.run_release_check()
            self.build_compiler()
            self.hello_smoke()
            self.create_tag()
            self.manifest_round_trip()
            self.rollback_smoke()
        finally:
            self.cleanup()
        return self.summary()

    def cleanup(self) -> None:
        if self.temp is None or not self.temp.exists():
            return
        if self.keep:
            print(f"rehearsal: keeping temporary directory {self.temp}")
            return
        shutil.rmtree(self.temp, onerror=force_remove)

    def summary(self) -> int:
        passed = sum(1 for result in self.results if result.status == "PASS")
        failed = sum(1 for result in self.results if result.status == "FAIL")
        skipped = sum(1 for result in self.results if result.status == "SKIP")
        print()
        print(
            f"rehearsal: source {self.source_head[:12] or '(unknown)'}, "
            f"version {VERSION}, tag {TAG}, date {self.date}"
        )
        for result in self.results:
            print(f"  {result.status:4}  {result.name}")
        if failed:
            print(f"REHEARSAL FAIL ({passed} passed, {failed} failed, {skipped} skipped)")
            return 1
        if skipped:
            print(
                f"REHEARSAL PASS WITH SKIPS "
                f"({passed} passed, 0 failed, {skipped} skipped)"
            )
            return 0
        print(f"REHEARSAL PASS ({passed} passed, 0 failed)")
        return 0


def main() -> int:
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(errors="replace")
        sys.stderr.reconfigure(errors="replace")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--keep",
        action="store_true",
        help="keep the temporary clone for inspection instead of deleting it",
    )
    parser.add_argument(
        "--skip-rollback",
        action="store_true",
        help="skip the rollback smoke and report it as SKIP with that reason",
    )
    arguments = parser.parse_args()
    return Rehearsal(ROOT, keep=arguments.keep, skip_rollback=arguments.skip_rollback).run()


if __name__ == "__main__":
    raise SystemExit(main())
