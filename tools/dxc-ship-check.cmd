@echo off
rem Shipped-DXC check (docs/09 §10.3), Windows lane: the frozen playable build renders with the DXC next to its
rem agf.exe while installed Windows SDKs are hidden (AGF_DXC_SDK=off), against the SDK DXC of the same build.
rem Usage (worktree root): tools\dxc-ship-check.cmd OUT_DIR PLAY_DIR BUILD_AGF_EXE
rem   PLAY_DIR = E:\rge\play\<name>-<commit> (agf.exe + dxcompiler.dll + dxil.dll + share\agf)
setlocal
set OUT=%~f1
set PLAY=%~2
set BUILD=%~3
if exist "%OUT%" rmdir /s /q "%OUT%"
mkdir "%OUT%"
set AGF_CAPTURE_PNG=1
set GATE=scene-gate --world examples/worlds/rivervale.world.json --only hero_castle --no-ablation --profile-frames 0
dir /b "%PLAY%" > "%OUT%\play-dir.txt"
echo [check] 1 shipped DXC, SDKs hidden
set AGF_DXC_SDK=off
"%PLAY%\agf.exe" --build-info > "%OUT%\play-build-info.json"
pushd "%PLAY%\share\agf"
"%PLAY%\agf.exe" %GATE% --out "%OUT%\gate-shipped" > "%OUT%\gate-shipped.log" 2>&1 || (popd & exit /b 1)
popd
echo [check] 2 no DXC anywhere (build exe, SDKs hidden): FXC with one log line
"%BUILD%" --build-info > "%OUT%\nodxc-build-info.json" 2> "%OUT%\nodxc-build-info.err"
set AGF_DXC_SDK=
echo [check] 3 dxcompiler.dll without dxil.dll (unsigned DXIL)
set AGF_DXC_DIR=E:\rge\tools\dxc\1.9.2609\nodxil
"%BUILD%" %GATE% --out "%OUT%\gate-nodxil" > "%OUT%\gate-nodxil.log" 2>&1
echo nodxil exit %errorlevel% > "%OUT%\gate-nodxil.exit"
set AGF_DXC_DIR=
echo [check] 4 SDK DXC 1.8.2502 (same build)
"%BUILD%" %GATE% --out "%OUT%\gate-sdk" > "%OUT%\gate-sdk.log" 2>&1 || exit /b 1
echo [check] done
