@echo off
setlocal enabledelayedexpansion
chcp 65001 >nul
pushd "%~dp0"

echo ==================================================
echo   MiRecord - Build Release ^& Export Executable
echo ==================================================

:: 1. Dung tien trinh MiRecord dang chay (tranh loi Access Denied khi ghi de .exe)
taskkill /F /IM MiRecord.exe >nul 2>&1
taskkill /F /IM mirecord.exe >nul 2>&1

:: 2. Chay build Release
echo [1/3] Dang bien dich MiRecord (cargo build --release)...
cargo build --release
if errorlevel 1 (
    echo [ERROR] Build that bai! Vui long kiem tra lai loi bien dich.
    popd
    exit /b 1
)

:: 3. Xuat file exe ra thu muc publish voi ten chuan MiRecord.exe
echo [2/3] Dang xuat file ra thu muc publish\MiRecord.exe...
if not exist "publish" mkdir "publish"
copy /Y "target\release\MiRecord.exe" "publish\MiRecord.tmp.exe" >nul
if errorlevel 1 (
    echo [ERROR] Khong the copy file MiRecord.exe sang thu muc publish!
    popd
    exit /b 1
)
if exist "publish\MiRecord.exe" del /F /Q "publish\MiRecord.exe" >nul
ren "publish\MiRecord.tmp.exe" "MiRecord.exe"

:: 4. Lam moi Icon Cache cua Windows
ie4uinit.exe -show >nul 2>&1

:: 5. Tuy chon don thu muc target neu truyen tham so --clean
if /I "%~1"=="--clean" goto do_clean
echo [3/3] Giu nguyen target cache cho lan build sau - dung "build.bat --clean" de xoa target.
goto done

:do_clean
echo [3/3] Dang don thu muc target (cargo clean)...
cargo clean

:done
echo.
echo [SUCCESS] Da xuat thanh cong: %~dp0publish\MiRecord.exe
popd
endlocal
exit /b 0
