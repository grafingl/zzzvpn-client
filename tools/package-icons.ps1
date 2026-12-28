# Pack the supplied artwork at the standard Windows icon sizes.
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$assets = Join-Path $PSScriptRoot '../crates/app/assets'
$assets=(Resolve-Path $assets).Path
if (-not ('ZzzIconMaster' -as [type])) {
    $libs='System.Drawing.Common','System.Drawing.Primitives','System.Private.Windows.Core','System.Private.Windows.GdiPlus','System.Runtime'
    Add-Type -ReferencedAssemblies $libs -Path "$PSScriptRoot/IconMaster.cs"
}
[ZzzIconMaster]::Build("$assets/ZZZvpn.png","$assets/ZZZvpn-alpha.png")
$logo = [Drawing.Image]::FromFile("$assets/ZZZvpn-alpha.png")
foreach ($kind in 'app','connected','disconnected') {
    $sizes=16,20,24,32,40,48,64,96,128,256
    $frames=foreach($n in $sizes){
        $bitmap=[Drawing.Bitmap]::new($n,$n)
        $g=[Drawing.Graphics]::FromImage($bitmap)
        $g.InterpolationMode=[Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.SmoothingMode=[Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $g.DrawImage($logo,0,0,$n,$n)
        if ($kind -ne 'app') {
            $brush=if($kind -eq 'connected'){[Drawing.Brushes]::LawnGreen}else{[Drawing.Brushes]::DarkGray}
            $g.FillEllipse([Drawing.Brushes]::Black,[float]($n*0.52),[float]($n*0.52),[float]($n*0.48),[float]($n*0.48))
            $g.FillEllipse($brush,[float]($n*0.59),[float]($n*0.59),[float]($n*0.36),[float]($n*0.36))
        }
        $memory=[IO.MemoryStream]::new()
        $bitmap.Save($memory,[Drawing.Imaging.ImageFormat]::Png)
        ,$memory.ToArray()
        $g.Dispose()
        $bitmap.Dispose()
        $memory.Dispose()
    }
    $w=[IO.BinaryWriter]::new([IO.File]::Create("$assets/$kind.ico"))
    $w.Write([uint16]0)
    $w.Write([uint16]1)
    $w.Write([uint16]$sizes.Count)
    $offset=6+16*$sizes.Count
    for($i=0;$i -lt $sizes.Count;$i++){
        $dim=$sizes[$i]%256
        $w.Write([byte[]]@($dim,$dim,0,0,1,0,32,0))
        $w.Write([uint32]$frames[$i].Length)
        $w.Write([uint32]$offset)
        $offset+=$frames[$i].Length
    }
    foreach($bytes in $frames){$w.Write([byte[]]$bytes)}
    $w.Dispose()
}
$logo.Dispose()
