@echo off
setlocal
set DEBUG_LOG=1
python "%~dp0..\deprecated\run_source.py" -m bilikara %*
exit /b %errorlevel%
