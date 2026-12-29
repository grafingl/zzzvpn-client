# Windows-only visual comparison. Use the original two complete images without resampling.
param([Parameter(Mandatory)][string]$Reference,[Parameter(Mandatory)][string]$Capture,[Parameter(Mandatory)][string]$Out)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$null=New-Item -ItemType Directory -Path $Out -Force
$left=[Drawing.Bitmap]::new((Resolve-Path -LiteralPath $Reference).Path)
$right=[Drawing.Bitmap]::new((Resolve-Path -LiteralPath $Capture).Path)
if($left.Width -ne $right.Width -or $left.Height -ne $right.Height){throw 'Use two frames at equal resolution.'}
try{
    $pair=[Drawing.Bitmap]::new(2*$left.Width,$left.Height)
    $mix=[Drawing.Bitmap]::new($left.Width,$left.Height)
    $pg=[Drawing.Graphics]::FromImage($pair)
    $mg=[Drawing.Graphics]::FromImage($mix)
    $attrs=[Drawing.Imaging.ImageAttributes]::new()
    $colors=[Drawing.Imaging.ColorMatrix]::new()
    $colors.Matrix33=0.5
    $attrs.SetColorMatrix($colors)
    $pg.DrawImageUnscaled($left,0,0)
    $pg.DrawImageUnscaled($right,$left.Width,0)
    $mg.DrawImageUnscaled($left,0,0)
    $rect=[Drawing.Rectangle]::new(0,0,$left.Width,$left.Height)
    $mg.DrawImage($right,$rect,0,0,$left.Width,$left.Height,[Drawing.GraphicsUnit]::Pixel,$attrs)
    $pair.Save((Join-Path $Out 'side-by-side.png'),[Drawing.Imaging.ImageFormat]::Png)
    $mix.Save((Join-Path $Out 'overlay-50.png'),[Drawing.Imaging.ImageFormat]::Png)
}finally{
    foreach($part in $pg,$mg,$attrs,$pair,$mix,$left,$right){if($part){$part.Dispose()}}
}
