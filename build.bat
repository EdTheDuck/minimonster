@echo off
rem Builds the release exe: target\release\minimonster.exe
setlocal
cd /d "%~dp0"
set rc=0

where cargo >nul 2>nul || (
    echo Rust is not installed. Get it from https://rustup.rs and run this again.
    set rc=1
    goto :end
)

cargo build --release || (
    echo.
    echo Build failed. See the errors above.
    tasklist /fi "imagename eq minimonster.exe" | findstr /i /c:"minimonster.exe" >nul && echo MiniMonster is running and locks the exe. Quit it from the tray menu and try again.
    set rc=1
    goto :end
)

echo.
echo Built %cd%\target\release\minimonster.exe

:end
rem Keep the window open when started by double-click.
echo %cmdcmdline% | findstr /i /c:"%~nx0" >nul && pause
exit /b %rc%
