# Generates the app icons (PNG + multi-size ICO) into src-tauri/icons.
# Usage: powershell -ExecutionPolicy Bypass -File scripts\make-icons.ps1
Add-Type -AssemblyName System.Drawing

$outDir = Join-Path $PSScriptRoot '..\src-tauri\icons'
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

function New-IconBitmap([int]$size) {
  $bmp = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
  $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  $g.Clear([System.Drawing.Color]::Transparent)

  $pad = [single]($size * 0.03)
  $rect = New-Object System.Drawing.RectangleF($pad, $pad, [single]($size - 2 * $pad), [single]($size - 2 * $pad))
  $r = [single]($size * 0.24)
  $d = [single](2 * $r)
  $path = New-Object System.Drawing.Drawing2D.GraphicsPath
  $path.AddArc($rect.X, $rect.Y, $d, $d, 180, 90)
  $path.AddArc([single]($rect.Right - $d), $rect.Y, $d, $d, 270, 90)
  $path.AddArc([single]($rect.Right - $d), [single]($rect.Bottom - $d), $d, $d, 0, 90)
  $path.AddArc($rect.X, [single]($rect.Bottom - $d), $d, $d, 90, 90)
  $path.CloseFigure()

  $c1 = [System.Drawing.Color]::FromArgb(255, 72, 132, 255)
  $c2 = [System.Drawing.Color]::FromArgb(255, 140, 88, 250)
  $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush($rect, $c1, $c2, [single]45)
  $g.FillPath($brush, $path)

  # soft highlight on the top half
  $g.SetClip($path)
  $hlRect = New-Object System.Drawing.RectangleF($rect.X, $rect.Y, $rect.Width, [single]($rect.Height * 0.55))
  $hl = New-Object System.Drawing.Drawing2D.LinearGradientBrush($hlRect, [System.Drawing.Color]::FromArgb(58, 255, 255, 255), [System.Drawing.Color]::FromArgb(0, 255, 255, 255), [single]90)
  $g.FillRectangle($hl, $hlRect)
  $g.ResetClip()

  $glyph = [string][char]0x8BD1  # "译"
  $fontSize = [single]($size * 0.58)
  $font = New-Object System.Drawing.Font('Microsoft YaHei UI', $fontSize, [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
  $sf = New-Object System.Drawing.StringFormat
  $sf.Alignment = [System.Drawing.StringAlignment]::Center
  $sf.LineAlignment = [System.Drawing.StringAlignment]::Center
  $sf.FormatFlags = [System.Drawing.StringFormatFlags]::NoWrap

  $shadowRect = New-Object System.Drawing.RectangleF(0, [single]($size * 0.03), $size, $size)
  $shadowBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(55, 18, 16, 60))
  $g.DrawString($glyph, $font, $shadowBrush, $shadowRect, $sf)

  $textRect = New-Object System.Drawing.RectangleF(0, [single](-$size * 0.01), $size, $size)
  $white = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::White)
  $g.DrawString($glyph, $font, $white, $textRect, $sf)

  $g.Dispose()
  return $bmp
}

function Get-PngBytes([int]$size) {
  $bmp = New-IconBitmap $size
  $ms = New-Object System.IO.MemoryStream
  $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
  $bytes = $ms.ToArray()
  $bmp.Dispose()
  $ms.Dispose()
  return , $bytes
}

# Standalone PNGs used by Tauri
$png32 = Get-PngBytes 32
[System.IO.File]::WriteAllBytes((Join-Path $outDir '32x32.png'), $png32)
[System.IO.File]::WriteAllBytes((Join-Path $outDir '128x128.png'), (Get-PngBytes 128))
[System.IO.File]::WriteAllBytes((Join-Path $outDir '128x128@2x.png'), (Get-PngBytes 256))

# Multi-size Windows ICO (PNG-compressed entries, supported since Vista)
$sizes = 16, 24, 32, 48, 64, 128, 256
$pngs = @{}
foreach ($s in $sizes) { $pngs[$s] = Get-PngBytes $s }

$icoPath = Join-Path $outDir 'icon.ico'
$fs = [System.IO.File]::Create($icoPath)
$bw = New-Object System.IO.BinaryWriter($fs)
$bw.Write([uint16]0)
$bw.Write([uint16]1)
$bw.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
foreach ($s in $sizes) {
  $b = $pngs[$s]
  $dim = if ($s -ge 256) { [byte]0 } else { [byte]$s }
  $bw.Write($dim)
  $bw.Write($dim)
  $bw.Write([byte]0)
  $bw.Write([byte]0)
  $bw.Write([uint16]1)
  $bw.Write([uint16]32)
  $bw.Write([uint32]$b.Length)
  $bw.Write([uint32]$offset)
  $offset += $b.Length
}
foreach ($s in $sizes) { $bw.Write($pngs[$s]) }
$bw.Flush()
$bw.Dispose()
$fs.Dispose()

Get-ChildItem $outDir | Select-Object Name, Length
