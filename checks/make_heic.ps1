param($Png,$Heic,[uint16]$Orientation)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
[void][Windows.Graphics.Imaging.BitmapDecoder,Windows.Graphics,ContentType=WindowsRuntime];[void][Windows.Graphics.Imaging.BitmapEncoder,Windows.Graphics,ContentType=WindowsRuntime];[void][Windows.Graphics.Imaging.SoftwareBitmap,Windows.Graphics,ContentType=WindowsRuntime]
$m=[System.WindowsRuntimeSystemExtensions].GetMethods()|?{$_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'}|select -First 1
$n=[System.WindowsRuntimeSystemExtensions].GetMethods()|?{$_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction'}
function W($o,[type]$t){$k=$m.MakeGenericMethod($t).Invoke($null,@($o));$k.Wait();$k.Result}
$i=[IO.WindowsRuntimeStreamExtensions]::AsRandomAccessStream([IO.File]::OpenRead($Png))
$d=W ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($i)) ([Windows.Graphics.Imaging.BitmapDecoder])
$b=W ($d.GetSoftwareBitmapAsync([Windows.Graphics.Imaging.BitmapPixelFormat]::Bgra8,[Windows.Graphics.Imaging.BitmapAlphaMode]::Ignore)) ([Windows.Graphics.Imaging.SoftwareBitmap])
$f=[IO.File]::Open($Heic,'Create','ReadWrite');$o=[IO.WindowsRuntimeStreamExtensions]::AsRandomAccessStream($f)
$e=W ([Windows.Graphics.Imaging.BitmapEncoder]::CreateAsync([Windows.Graphics.Imaging.BitmapEncoder]::HeifEncoderId,$o)) ([Windows.Graphics.Imaging.BitmapEncoder])
$e.SetSoftwareBitmap($b)
if($Orientation -gt 1){$s=New-Object Windows.Graphics.Imaging.BitmapPropertySet;[Collections.Generic.IDictionary[string,Windows.Graphics.Imaging.BitmapTypedValue]].GetMethod('Add').Invoke($s,@('System.Photo.Orientation',(New-Object Windows.Graphics.Imaging.BitmapTypedValue $Orientation,([Windows.Foundation.PropertyType]::UInt16)).PSObject.BaseObject));$n.Invoke($null,@($e.BitmapProperties.SetPropertiesAsync($s))).Wait()}
$n.Invoke($null,@($e.FlushAsync())).Wait();$f.Dispose()
