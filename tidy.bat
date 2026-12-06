@echo off
rem Free disk space: delete build output that is only a cache (the Linux/macOS check
rem builds, cargo's incremental caches and scratch folder, staged packages, Python caches
rem and stray temp files). Your game files, saves, recordings, videos and music pack are
rem never touched.
rem
rem   tidy.bat            tidy up
rem   tidy.bat -Preview   list what would be removed and how much space it frees
rem   tidy.bat -Deep      also remove all of target\ (a full cargo clean) and .cache\
rem
rem Run it by double-clicking or from a terminal; the window stays open when double-clicked.
setlocal
cd /d "%~dp0"

powershell -NoProfile -ExecutionPolicy Bypass -File "tools\tidy.ps1" %*
set "code=%errorlevel%"

rem Double-clicking passes no arguments: keep the window open to read the result.
if "%~1"=="" echo %cmdcmdline% | find /i "%~f0" >nul && pause
exit /b %code%
