@echo off
setlocal
set "PCC_OCR_MODELS=%~dp0pcc\ocr-models"
set "PCC_OCR_KEYS=%~dp0pcc\ppocr_keys.txt"
"%~dp0pcc\pcc.exe" %*
