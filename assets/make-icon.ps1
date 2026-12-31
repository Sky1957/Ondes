# Dessine l'icône « Ondes » : un téléphone qui émet des ondes, sur un carré arrondi en dégradé bleu.
# Produit assets\Ondes.ico (16 → 256 px) et des PNG (logo pour Stream Deck, aperçus).
Add-Type -AssemblyName System.Drawing
$out = $PSScriptRoot

function New-RoundRect([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90); $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90); $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure(); return $p
}

# Logo dessiné sur une grille de 256 puis mis à l'échelle ; les petites tailles sont simplifiées.
function Draw-Logo([int]$size, [bool]$background = $true) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'; $g.Clear([System.Drawing.Color]::Transparent)
    $k = $size / 256.0
    $g.ScaleTransform($k, $k)
    $shift = -10  # recentre téléphone + ondes
    $small = $size -le 24

    if ($background) {
        $g.ResetTransform(); $g.ScaleTransform($k, $k)
        # Carré arrondi façon icônes Windows 11, dégradé bleu + léger reflet en haut
        $bgPath = New-RoundRect 8 8 240 240 56
        $grad = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.PointF]::new(8, 8)), ([System.Drawing.PointF]::new(248, 248)),
            ([System.Drawing.Color]::FromArgb(255, 92, 210, 255)), ([System.Drawing.Color]::FromArgb(255, 10, 94, 215))
        $g.FillPath($grad, $bgPath)
        # Reflet : fondu progressif sur la moitié haute, sans cassure
        $shine = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.PointF]::new(0, 8)), ([System.Drawing.PointF]::new(0, 248)),
            ([System.Drawing.Color]::FromArgb(70, 255, 255, 255)), ([System.Drawing.Color]::FromArgb(0, 255, 255, 255))
        $cb = New-Object System.Drawing.Drawing2D.ColorBlend 3
        $cb.Colors = @([System.Drawing.Color]::FromArgb(64, 255, 255, 255), [System.Drawing.Color]::FromArgb(0, 255, 255, 255), [System.Drawing.Color]::FromArgb(0, 255, 255, 255))
        $cb.Positions = @([single]0, [single]0.55, [single]1)
        $shine.InterpolationColors = $cb
        $g.FillPath($shine, $bgPath)
        $edge = New-Object System.Drawing.Pen ([System.Drawing.Color]::FromArgb(60, 0, 40, 110)), 3
        $g.DrawPath($edge, $bgPath)
    }

    $white = [System.Drawing.Color]::White
    # Téléphone : corps blanc, écran en creux teinté, encoche
    $g.TranslateTransform($shift, 0, [System.Drawing.Drawing2D.MatrixOrder]::Prepend)
    $phone = New-RoundRect 52 44 86 168 20
    $g.FillPath((New-Object System.Drawing.SolidBrush $white), $phone)
    if (-not $small) {
        $screen = New-RoundRect 62 60 66 128 9
        $sg = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.PointF]::new(62, 60)), ([System.Drawing.PointF]::new(128, 188)),
            ([System.Drawing.Color]::FromArgb(255, 40, 150, 240)), ([System.Drawing.Color]::FromArgb(255, 12, 80, 190))
        $g.FillPath($sg, $screen)
        # Petite note de musique sur l'écran
        $note = New-Object System.Drawing.SolidBrush $white
        $g.FillEllipse($note, 78, 132, 22, 17)
        $g.FillRectangle($note, 95, 98, 6, 42)
        $g.FillPolygon($note, [System.Drawing.PointF[]]@([System.Drawing.PointF]::new(95, 98), [System.Drawing.PointF]::new(114, 106), [System.Drawing.PointF]::new(114, 117), [System.Drawing.PointF]::new(101, 111)))
        $g.FillEllipse((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255, 12, 80, 190))), 89, 196, 12, 8)
    }

    # Ondes qui partent du téléphone
    $waves = if ($small) { @(@(46, 255, 22), @(84, 230, 22)) } else { @(@(40, 255, 14), @(70, 225, 14), @(100, 180, 14)) }
    foreach ($w in $waves) {
        $r = $w[0]; $pen = New-Object System.Drawing.Pen ([System.Drawing.Color]::FromArgb($w[1], 255, 255, 255)), $w[2]
        $pen.StartCap = 'Round'; $pen.EndCap = 'Round'
        $g.DrawArc($pen, 128 - $r, 128 - $r, 2 * $r, 2 * $r, -42, 84)
    }
    $g.Dispose()
    return $bmp
}

# --- PNG ---
foreach ($s in 16, 24, 32, 48, 64, 72, 128, 144, 256, 512) {
    $b = Draw-Logo $s; $b.Save((Join-Path $out "Ondes-$s.png"), [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose()
}

# --- ICO (entrées PNG, format accepté par Windows Vista+) ---
$sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
$images = foreach ($s in $sizes) {
    $b = Draw-Logo $s; $ms = New-Object System.IO.MemoryStream
    $b.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose()
    , $ms.ToArray()
}
$fs = [System.IO.File]::Create((Join-Path $out "Ondes.ico")); $bw = New-Object System.IO.BinaryWriter $fs
$bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $s = $sizes[$i]; $dim = if ($s -ge 256) { 0 } else { $s }
    $bw.Write([byte]$dim); $bw.Write([byte]$dim); $bw.Write([byte]0); $bw.Write([byte]0)
    $bw.Write([uint16]1); $bw.Write([uint16]32); $bw.Write([uint32]$images[$i].Length); $bw.Write([uint32]$offset)
    $offset += $images[$i].Length
}
foreach ($img in $images) { $bw.Write($img) }
$bw.Close()
Write-Output "Icône générée : $(Join-Path $out 'Ondes.ico')"
