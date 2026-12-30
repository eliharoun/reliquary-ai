@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "launcher_root=%~dp0"
rem Remove the folder separator. At a drive root keep it and escape it for argv.
set "vault_arg=%launcher_root:~0,-1%"
if "%launcher_root%"=="%~d0\" set "vault_arg=%launcher_root%\"
set "RELIQUARY_OFFLINE=1"
set "HF_TOKEN="
set "HTTP_PROXY="
set "HTTPS_PROXY="
set "ALL_PROXY="
set "ERRORLEVEL="
if /i not "%PROCESSOR_ARCHITECTURE%"=="AMD64" exit /b 6
if not exist "%launcher_root%reliquary\x86_64-pc-windows-msvc\reliquary.exe" exit /b 6
pushd "%SystemRoot%\System32" || exit /b 6
"%launcher_root%reliquary\x86_64-pc-windows-msvc\reliquary.exe" open --vault "%vault_arg%"
set "status=%ERRORLEVEL%"
popd
exit /b %status%
