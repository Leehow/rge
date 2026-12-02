# Functional verification for ARCH-M0 on native Windows leehowpc:
# verifies that `[profile.dev-opt]` and `[target.x86_64-pc-windows-msvc] linker = "rust-lld"`
# compile, link, run CLI probes, and pass CPU unit tests under `--offline --locked`.
# Non-exclusive functional check only (not an official exclusive-window baseline).
param(
    [Parameter(Mandatory=$true)][ValidateSet('cargo')][string]$BuildTool,
    [switch]$RequireCold
)
$ErrorActionPreference = 'Continue'
Set-StrictMode -Version Latest

Write-Output '===ENV==='
& $BuildTool --version
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& rustc -V
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$devOptDir = Join-Path $env:CARGO_TARGET_DIR 'dev-opt'
$devOptExisted = Test-Path -LiteralPath $devOptDir
Write-Output "HOST=$env:COMPUTERNAME COMMIT=$env:AGF_BUILD_COMMIT TREE=$env:AGF_BUILD_TREE CARGO_JOBS=$env:CARGO_BUILD_JOBS"
Write-Output "TARGET_LEAF=$(Split-Path $env:CARGO_TARGET_DIR -Leaf) COLD_TARGET=$(-not $devOptExisted)"
if ($RequireCold -and $devOptExisted) {
    Write-Error "Expected cold dev-opt target, but $devOptDir already exists."
    exit 2
}

Write-Output '===BUILD_DEV_OPT==='
$t0 = Get-Date
$buildOut = & $BuildTool build --offline --locked --profile dev-opt -p agf-cli --bin agf -v 2>&1
$rc = $LASTEXITCODE
$dt = [Math]::Round(((Get-Date) - $t0).TotalSeconds, 2)
$lines = @($buildOut | ForEach-Object { "$_" })
$lldLines = @($lines | Where-Object { $_ -match 'linker=rust-lld' })
$compiledLines = @($lines | Where-Object { $_ -match '^\s*Compiling ' })
$freshLines = @($lines | Where-Object { $_ -match '^\s*Fresh ' })
$agfCliCmd = @($lldLines | Where-Object { $_ -match '--crate-name agf\b' })
Write-Output "COMPILED_CRATES=$($compiledLines.Count) FRESH_CRATES=$($freshLines.Count) RUST_LLD_INVOCATIONS=$($lldLines.Count)"
$lldLines | Select-Object -First 2 | ForEach-Object { Write-Output $_ }
$agfCliCmd | Select-Object -Last 1 | ForEach-Object { Write-Output $_ }
$lines | Where-Object { $_ -match 'Compiling agf-|Fresh agf-|Finished|warning:|error' } | Select-Object -Last 30 | ForEach-Object { Write-Output $_ }
Write-Output "BUILD_RC=$rc WALL_S=$dt"
if ($rc -ne 0) {
    Write-Output '===BUILD_TAIL==='
    $lines | Select-Object -Last 60 | ForEach-Object { Write-Output $_ }
    exit $rc
}

Write-Output '===AGF_PROBES==='
$exe = Join-Path $env:CARGO_TARGET_DIR 'dev-opt\agf.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    Write-Error "Missing built binary: $exe"
    exit 1
}
$sizeMb = [Math]::Round((Get-Item -LiteralPath $exe).Length / 1MB, 2)
Write-Output "EXE_SIZE_MB=$sizeMb"
& $exe --build-info
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $exe --check-args-version
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $exe --gpu-hooks-version
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Output '===CPU_TESTS==='
& $BuildTool test --offline --locked --profile dev-opt -p agf-protocol -p agf-core
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Output '===VERIFY_DONE==='
