@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "launcher_root=%~dp0"
set "RELIQUARY_OFFLINE=1"
set "HF_TOKEN="
set "HTTP_PROXY="
set "HTTPS_PROXY="
set "ALL_PROXY="
set "ERRORLEVEL="
if /i not "%PROCESSOR_ARCHITECTURE%"=="AMD64" exit /b 6
if not exist "%launcher_root%reliquary\x86_64-pc-windows-msvc\reliquary.exe" exit /b 6
pushd "%SystemRoot%\System32" || exit /b 6
"%launcher_root%reliquary\x86_64-pc-windows-msvc\reliquary.exe" open --vault "%launcher_root%."
set "status=%ERRORLEVEL%"
popd
exit /b %status%
