@echo off
setlocal
node "%~dp0orca-discord" %*
exit /b %ERRORLEVEL%
