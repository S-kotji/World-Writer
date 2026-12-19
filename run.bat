@echo off
setlocal
title Writer World
cd /d "%~dp0writer-world-app"
if errorlevel 1 goto project_dir_failed

rem rustup puts cargo here; add it to PATH for this window if it is missing.
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul
if errorlevel 1 goto no_rust
if not exist "Cargo.toml" goto project_dir_failed

echo Building Writer World - Working-78.98...
rem Remove the old EXE so a failed build cannot launch a stale version.
if exist "%~dp0WriterWorld.exe" del /q "%~dp0WriterWorld.exe"
if errorlevel 1 goto build_failed
if exist "%~dp0BUILD_VERSION.txt" del /q "%~dp0BUILD_VERSION.txt"
if errorlevel 1 goto build_failed

if not exist "%~dp0writer-world-app\target" echo Cache not found: the first build downloads and compiles everything (slow). Keep the writer-world-app folder between builds.
if not exist "%~dp0writer-world-app\Cargo.lock" echo Cargo.lock not found: dependency versions will be resolved again. Keep the file from the previous build.
cargo build --release
if errorlevel 1 goto build_failed
if not exist "target\release\writer-world-app.exe" goto exe_missing
copy /y "target\release\writer-world-app.exe" "%~dp0WriterWorld.exe" >nul
if errorlevel 1 goto copy_failed

echo v0.80-beta.8>"%~dp0BUILD_VERSION.txt"
if errorlevel 1 goto version_failed
echo.
echo Done: WriterWorld.exe (Working-78.98)
echo Starting Writer World...
start "" "%~dp0WriterWorld.exe"
if errorlevel 1 goto launch_failed
goto finish

:no_rust
echo.
echo Rust is not installed.
echo 1. Open https://rustup.rs and run rustup-init.exe with default options.
echo 2. When asked, allow installing Visual Studio C++ Build Tools.
echo 3. Close this window, open a new one and run run.bat again.
goto finish

:project_dir_failed
echo.
echo ERROR: The writer-world-app folder or Cargo.toml was not found.
echo Make sure run.bat is next to the writer-world-app folder.
goto finish

:build_failed
echo.
echo ERROR: Cargo build failed with exit code %errorlevel%.
echo The old EXE was removed to prevent running stale code.
echo Copy the error text above and send it.
goto finish

:exe_missing
echo.
echo ERROR: Build finished but target\release\writer-world-app.exe was not found.
goto finish

:copy_failed
echo.
echo ERROR: Could not copy the newly built EXE.
goto finish

:version_failed
echo.
echo ERROR: Could not write BUILD_VERSION.txt.
goto finish

:launch_failed
echo.
echo ERROR: Windows could not start WriterWorld.exe.
goto finish

:finish
echo.
echo The build window will remain open until you press a key.
pause
endlocal
