$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$source = Join-Path $root 'pcc\src'
$output = Join-Path $root 'pcc'
$csc = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\MSBuild\Current\Bin\Roslyn\csc.exe'
$wpf = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\WPF'
$reference = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319'
$sources = @('PccNative.cs','PccControl.cs','PccUia.cs','PccShot.cs','PccCli.cs','PccObserve.cs')
$tmp = Join-Path $env:TEMP ('desktop-control-build-' + [guid]::NewGuid().ToString('N') + '.exe')
try {
  & $csc -nologo -target:exe -platform:x64 -optimize+ -langversion:latest -nullable:enable `
    "-out:$tmp" "-r:$reference\System.dll" "-r:$reference\System.Core.dll" `
    "-r:$reference\System.Drawing.dll" "-r:$wpf\UIAutomationClient.dll" `
    "-r:$wpf\UIAutomationTypes.dll" "-r:$wpf\UIAutomationClientsideProviders.dll" `
    "-r:$wpf\WindowsBase.dll" `
    (($sources | ForEach-Object { Join-Path $source $_ }))
  if ($LASTEXITCODE -ne 0) { throw "pcc compilation failed ($LASTEXITCODE)" }
  try { Copy-Item -LiteralPath $tmp -Destination "$output\pcc.exe" -Force }
  catch { throw "Close any running pcc.exe and retry. $($_.Exception.Message)" }
  Write-Output "Built $output\pcc.exe with Roslyn $((& $csc -version | Select-Object -First 1))"
} finally { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
