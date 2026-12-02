@echo off
setlocal
rem Run inside a dedicated Rex console from the repository root.
if "%~1"=="" (echo Usage: scripts\Measure-RexDamage.cmd NEW_LOG_DIRECTORY 1>&2 & exit /b 1)
if not exist target\release\kitty-probe.exe exit /b 1
if exist "%~1" (echo Refusing to overwrite an existing directory. 1>&2 & exit /b 1)
mkdir "%~1" || exit /b 1
set "logs=%~f1"
for %%C in (blink input scroll idle mixed) do (
  for %%M in (full dirty auto) do call :measure %%C %%M 1 || exit /b 1
  for %%M in (dirty auto full) do call :measure %%C %%M 2 || exit /b 1
  for %%M in (auto full dirty) do call :measure %%C %%M 3 || exit /b 1
)
exit /b 0
:measure
target\release\kitty-probe.exe compare --case %1 --mode %2 --frames 20 2>"%logs%\%1-%2-%3.log"
exit /b %errorlevel%
