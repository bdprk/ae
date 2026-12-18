param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]] $Arguments
)

# Run the checkout's ae binary with an ASCII build directory and the bundled
# standard library. Windows builds cannot link when the target directory path
# contains non-ASCII characters (this checkout lives under 用户\桌面), so the
# cargo target directory stays outside the repository.

$root = Split-Path -Parent (Split-Path -Parent $PSCommandPath)
$targetDir = if ($env:AE_TARGET_DIR) { $env:AE_TARGET_DIR } else { Join-Path $env:LOCALAPPDATA "ae-target" }
$exe = Join-Path $targetDir "debug\ae.exe"
$env:AE_STD = Join-Path $root "std"

if (-not (Test-Path $exe)) {
    $env:CARGO_TARGET_DIR = $targetDir
    Push-Location $root
    try {
        cargo +1.100.1-x86_64-pc-windows-gnu build --bin ae --locked
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
    finally {
        Pop-Location
    }
}

& $exe @Arguments
exit $LASTEXITCODE
