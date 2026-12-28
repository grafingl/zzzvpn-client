# Verify all embedded PNG frames without writing to Explorer's icon cache.
param([string]$Preview)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$assets=Join-Path $PSScriptRoot '../crates/app/assets'
foreach($kind in 'app','connected','disconnected'){
    $stream=[IO.File]::OpenRead((Resolve-Path "$assets/$kind.ico").Path)
    $reader=[IO.BinaryReader]::new($stream)
    try{
        if($reader.ReadUInt32() -ne 65536 -or $reader.ReadUInt16() -ne 10){throw 'Bad ICO header'}
        foreach($size in 16,20,24,32,40,48,64,96,128,256){
            $bytes=$reader.ReadBytes(8)
            $len=$reader.ReadUInt32()
            $start=$reader.ReadUInt32()
            $back=$stream.Position
            $stream.Position=$start
            $png=[IO.MemoryStream]::new($reader.ReadBytes($len))
            $stream.Position=$back
            $pic=[Drawing.Bitmap]::new($png)
            if($pic.Width -ne $size -or $pic.Height -ne $size -or $pic.GetPixel(0,0).A -ne 0 -or $pic.GetPixel($size-1,0).A -ne 0 -or $pic.GetPixel($size/2,$size/2).A -lt 240){throw "Invalid alpha $kind $size"}
            if($kind -eq 'connected' -and $pic.GetPixel([int]($size*.75),[int]($size*.75)).G -lt 195){throw "Indicator absent $size"}
            $pic.Dispose()
            $png.Dispose()
        }
        "$kind 10 frames checked"
    }finally{$reader.Dispose()}
}
$img=[Drawing.Bitmap]::new((Resolve-Path "$assets/ZZZvpn-alpha.png").Path)
if($img.GetPixel(10,10).A -ne 0 -or $img.GetPixel(280,730).A -ne 255 -or $img.GetPixel(500,500).A -ne 255){throw 'Invalid master alpha'}
if($Preview){
    $check=[Drawing.Bitmap]::new(1024,256)
    $g=[Drawing.Graphics]::FromImage($check)
    $g.InterpolationMode=[Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $i=0
    foreach($brush in [Drawing.Brushes]::White,[Drawing.Brushes]::Gray,[Drawing.Brushes]::Black,[Drawing.Brushes]::DodgerBlue){
        $g.FillRectangle($brush,$i,0,256,256)
        $g.DrawImage($img,$i,0,256,256)
        $i+=256
    }
    $check.Save($Preview,[Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose()
    $check.Dispose()
}
$img.Dispose()
