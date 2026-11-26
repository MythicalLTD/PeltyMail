@echo off
REM Thin launcher so Windows can run:  make.cmd setup
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0make.ps1" %*
