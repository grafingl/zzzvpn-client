# Verify the individual ICO frames, and optionally the default icon of a built client.
param([string]$Preview, [string]$ClientExe)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$assets=Join-Path $PSScriptRoot '../crates/app/assets'
function Assert-ZzzClientIcon([Drawing.Bitmap]$Image) {
    foreach ($x in 0,($Image.Width-1)) {
        $top=$Image.GetPixel($x,0)
        $bottom=$Image.GetPixel($x,$Image.Height-1)
        if ($top.A -ne 255 -or $top.R -lt 200 -or $top.G -lt 75 -or $top.G -gt 155 -or $top.B -gt 60) {
            throw "Missing orange client background at $($Image.Width) px"
        }
        if ($bottom.A -ne 255 -or $bottom.R -gt 60 -or $bottom.G -gt 45 -or $bottom.B -gt 45) {
            throw "Missing client caption band at $($Image.Width) px"
        }
    }
}
foreach($kind in 'client','app','connected','disconnected'){
    $sizes=if($kind -eq 'client'){16,20,24,28,32,40,48,56,60,64,72,84,96,120,128,144,168,192,256}else{16,20,24,32,40,48,64,96,128,256}
    $stream=[IO.File]::OpenRead((Resolve-Path "$assets/$kind.ico").Path)
    $reader=[IO.BinaryReader]::new($stream)
    try{
        if($reader.ReadUInt32() -ne 65536 -or $reader.ReadUInt16() -ne $sizes.Count){throw "Bad ICO header in $kind"}
        foreach($size in $sizes){
            $bytes=$reader.ReadBytes(8)
            if($bytes[0] -ne $size%256 -or $bytes[1] -ne $size%256 -or $bytes[6] -ne 32){throw "Invalid entry $kind $size"}
            $len=$reader.ReadUInt32()
            $start=$reader.ReadUInt32()
            $back=$stream.Position
            $stream.Position=$start
            $png=[IO.MemoryStream]::new($reader.ReadBytes($len))
            $stream.Position=$back
            $pic=[Drawing.Bitmap]::new($png)
            try {
                if($pic.Width -ne $size -or $pic.Height -ne $size -or $pic.GetPixel($size/2,$size/2).A -lt 240){throw "Invalid image $kind $size"}
                if ($kind -eq 'client') {
                    Assert-ZzzClientIcon $pic
                } elseif ($pic.GetPixel(0,0).A -ne 0 -or $pic.GetPixel($size-1,0).A -ne 0) {
                    throw "Invalid alpha $kind $size"
                }
                if($kind -eq 'connected' -and $pic.GetPixel([int]($size*.75),[int]($size*.75)).G -lt 195){throw "Indicator absent $size"}
            } finally { $pic.Dispose(); $png.Dispose() }
        }
        "$kind $($sizes.Count) frames checked"
    }finally{$reader.Dispose()}
}
if ($ClientExe) {
    $icon=[Drawing.Icon]::ExtractAssociatedIcon((Resolve-Path -LiteralPath $ClientExe).Path)
    if (!$icon) {throw 'No default icon in client executable'}
    try {
        $bitmap=$icon.ToBitmap()
        try { Assert-ZzzClientIcon $bitmap } finally { $bitmap.Dispose() }
    } finally { $icon.Dispose() }
    'Default client icon checked'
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
