@echo off
rem Run in a dedicated visible Rex pane. Keep stdin/stdout attached to the console.
setlocal
if "%~1"=="" (
    echo Usage: %~nx0 NEW_LOG_DIRECTORY [WxH] 1>&2
    exit /b 1
)
set "exe=%~dp0..\target\release\ttb.exe"
if not exist "%exe%" (
    echo Build ttb with cargo build --release --locked --offline first. 1>&2
    exit /b 1
)
set "out=%~f1"
set "pixels=1920x1080"
if not "%~2"=="" set "pixels=%~2"
if exist "%out%" (
    echo Use a new log directory. 1>&2
    exit /b 1
)
mkdir "%out%" || exit /b 1
rem Four 30-frame runs per mode. Balance their positions and predecessors.
call :round 1 1 4 16 8 || exit /b 1
call :round 2 4 8 1 16 || exit /b 1
call :round 3 8 16 4 1 || exit /b 1
call :round 4 16 1 8 4 || exit /b 1
echo Complete: "%out%"
exit /b 0

:round
for %%B in (%2 %3 %4 %5) do (
    echo Round %1, %%B APCs per write
    "%exe%" bench --pixels "%pixels%" --frames 30 --batch-apcs %%B 2>"%out%\apcs%%B-r%1.log" || (
        echo Failed; see "%out%\apcs%%B-r%1.log". 1>&2
        exit /b 1
    )
)
exit /b 0
