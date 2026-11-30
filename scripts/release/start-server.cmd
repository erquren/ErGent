@echo off
cd /d "%~dp0"
if /i "%ERGENT_AUTO_UPDATE%"=="idle" goto managed
"%~dp0ergent-server.exe" run --web "%~dp0web" %*
exit /b %errorlevel%
:managed
python "%~dp0auto_update.py" server %*
