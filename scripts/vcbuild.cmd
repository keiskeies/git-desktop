@echo off
REM Build inside a fully native MSVC environment.
REM Needed because the agent shell inherits an MSYS environment where cl.exe cannot
REM spawn its c1.dll front-end (linker error D8050), see scripts/vcbuild.sh.
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul
if errorlevel 1 exit /b 1
cd /d "D:\item\ai-git"
%*
