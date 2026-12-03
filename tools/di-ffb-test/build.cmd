@echo off
rem Compile di_ffb_test.exe (x64) avec Visual Studio.
setlocal
set "PF86=%ProgramFiles(x86)%"
if not defined PF86 set "PF86=C:\Program Files (x86)"
"%PF86%\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath > "%TEMP%\x360wheel-vsdir.txt" || exit /b 1
set /p VS=<"%TEMP%\x360wheel-vsdir.txt"
del /q "%TEMP%\x360wheel-vsdir.txt" 2>nul
if not defined VS (echo Visual Studio introuvable & exit /b 1)
call "%VS%\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
cd /d "%~dp0"
cl /nologo /EHsc /W3 /utf-8 di_ffb_test.cpp /Fe:di_ffb_test.exe dinput8.lib dxguid.lib user32.lib ole32.lib kernel32.lib || exit /b 1
del /q di_ffb_test.obj 2>nul
