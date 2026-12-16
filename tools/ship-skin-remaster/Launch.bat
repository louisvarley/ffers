@echo off
cd /d "%~dp0"
python workshop.py
if errorlevel 1 pause
