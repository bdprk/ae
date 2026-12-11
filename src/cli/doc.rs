use std::{env, fs, path::Path, process::Command};

use super::{build_c, Failure, TempDir};

/// Renders doc comments as Markdown: one section per block, headed by the
/// declaration the block sits above. Text is passed through unchanged so a
/// doc comment can use any Markdown the author wants.
pub(crate) fn doc_render(path: &Path, source: &str) -> Result<u8, Failure> {
    let blocks = ae_syntax::doc_blocks(source);
    if blocks.is_empty() {
        println!("{}: no doc comments", path.display());
        return Ok(0);
    }
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    println!("# {name}\n");
    for block in blocks {
        if !block.declaration.is_empty() {
            println!("## `{}`\n", block.declaration);
        }
        println!("{}", block.text);
    }
    Ok(0)
}

/// Compiles and runs every fenced example in the file's doc comments. Each
/// example is a complete program; a failure names the file and the line of the
/// opening fence, not the generated temporary file.
pub(crate) fn doc_test(path: &Path, source: &str) -> Result<u8, Failure> {
    let examples = ae_syntax::doc_examples(source)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if examples.is_empty() {
        println!("{}: no doc examples", path.display());
        return Ok(0);
    }
    let config = ae_compiler::ae_codegen_c::EmitConfig {
        target: ae_compiler::ae_layout::TargetSpec::host(),
        emit_main_wrapper: true,
    };
    let mut failures = 0;
    for example in &examples {
        let directory = TempDir::create(&env::temp_dir())?;
        let file = directory.0.join("doc-example.ae");
        let outcome = fs::write(&file, &example.source)
            .map_err(|error| format!("{}: {error}", file.display()))
            .and_then(|()| ae_compiler::compile_path_pure_mir_to_c(&file, &config))
            .and_then(|c| build_c(&c, &directory.0, false, false, false, None))
            .and_then(|exe| Command::new(&exe).output()
                .map_err(|error| format!("cannot start doc example: {error}")));
        match outcome {
            Ok(output) if output.status.success() => {
                println!("ok: doc example at {}:{}", path.display(), example.line);
            }
            Ok(output) => {
                failures += 1;
                let code = output.status.code()
                    .map_or_else(|| "abnormally".to_owned(), |code| code.to_string());
                eprintln!("{}:{}: doc example exited with {}", path.display(), example.line, code);
            }
            Err(error) => {
                failures += 1;
                eprintln!("{}:{}: doc example failed: {error}", path.display(), example.line);
            }
        }
    }
    println!("{}: {} doc example(s), {} failed", path.display(), examples.len(), failures);
    Ok(if failures == 0 { 0 } else { 1 })
}
