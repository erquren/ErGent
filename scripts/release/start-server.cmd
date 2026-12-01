@echo off
setlocal
cd /d "%~dp0"
if not defined ERGENT_WEB set "ERGENT_WEB=%~dp0web"
"%~dp0ergent-server.exe" run %*
