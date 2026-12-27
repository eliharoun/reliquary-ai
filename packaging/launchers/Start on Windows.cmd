@echo off
setlocal DisableDelayedExpansion
set "RELIQUARY_OFFLINE=1"
set "HF_TOKEN="
set "HTTP_PROXY="
set "HTTPS_PROXY="
set "ALL_PROXY="
set "ERRORLEVEL="
if /i not "%PROCESSOR_ARCHITECTURE%"=="AMD64" exit /b 6
if not exist "%~dp0reliquary\x86_64-pc-windows-msvc\reliquary.exe" exit /b 6
pushd "%SystemRoot%\System32" || exit /b 6
"%~dp0reliquary\x86_64-pc-windows-msvc\reliquary.exe" open --vault "%~dp0."
set "status=%ERRORLEVEL%"
popd
exit /b %status%
