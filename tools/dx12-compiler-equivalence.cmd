@echo off
rem DX12 shader compiler equivalence (docs/09 §10.3): rivervale hero_castle rendered with DXC twice
rem (run-to-run repeatability) and with FXC once, each in its own process, lossless PNGs for
rem tools/pixel_diff.py. Usage (worktree root, after a release build):
rem   tools\dx12-compiler-equivalence.cmd OUT_DIR AGF_EXE
setlocal
set OUT=%~1
set AGF=%~2
if not exist "%AGF%" (echo dx12-compiler-equivalence: %AGF% not found & exit /b 2)
if exist "%OUT%" rmdir /s /q "%OUT%"
mkdir "%OUT%"
set AGF_CAPTURE_PNG=1
set GATE=scene-gate --world examples/worlds/rivervale.world.json --only hero_castle --no-ablation --profile-frames 0
"%AGF%" --build-info > "%OUT%\build-info.json"
"%AGF%" %GATE% --out "%OUT%\gate-dxc" > "%OUT%\gate-dxc.log" 2>&1 || exit /b 1
"%AGF%" %GATE% --out "%OUT%\gate-dxc-2" > "%OUT%\gate-dxc-2.log" 2>&1 || exit /b 1
"%AGF%" --dx12-compiler fxc %GATE% --out "%OUT%\gate-fxc" > "%OUT%\gate-fxc.log" 2>&1 || exit /b 1
echo dx12-compiler-equivalence: done
