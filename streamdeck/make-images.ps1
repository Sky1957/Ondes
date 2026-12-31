# Génère les images de l'addon Stream Deck, dans l'esprit du Centre de contrôle d'iOS :
# fond sombre en dégradé, boutons ronds qui s'allument aux couleurs système Apple, pictogrammes
# pleins aux angles arrondis. Tout est vectoriel (aucune police ni icône Apple embarquée).
param([string]$Out = (Join-Path $PSScriptRoot "com.sky.apbcplus.sdPlugin\imgs"))
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Force $Out | Out-Null

function C($a, $r, $g, $b) { [System.Drawing.Color]::FromArgb($a, $r, $g, $b) }
$Blue   = C 255 10 132 255     # bleu système (mode sombre)
$Orange = C 255 255 159 10
$Red    = C 255 255 69 58
$White  = C 255 255 255 255
$Dim    = C 255 120 120 128
$Bubble = C 38 255 255 255     # bouton rond éteint (verre dépoli)

# ---------- Outils de dessin (grille de 144 px) ----------

function RR([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath; $d = 2 * $r
    $p.AddArc($x, $y, $d, $d, 180, 90); $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90); $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure(); return $p
}
function Brush($c) { New-Object System.Drawing.SolidBrush $c }
function RoundPen($c, [float]$w) { $p = New-Object System.Drawing.Pen $c, $w; $p.StartCap = 'Round'; $p.EndCap = 'Round'; $p.LineJoin = 'Round'; $p }

# Polygone plein aux coins arrondis (comme les glyphes « .fill » d'Apple)
function Soft-Polygon($g, $c, [float[]]$pts, [float]$round = 7) {
    $pp = for ($i = 0; $i -lt $pts.Count; $i += 2) { [System.Drawing.PointF]::new($pts[$i], $pts[$i + 1]) }
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath; $path.AddPolygon([System.Drawing.PointF[]]$pp)
    $g.FillPath((Brush $c), $path); $g.DrawPath((RoundPen $c $round), $path)
}

# ---------- Pictogrammes (centrés sur cx, cy ; taille de référence ≈ 40 px) ----------

function G-Phone($g, $c, $cx, $cy) {
    $g.DrawPath((RoundPen $c 5), (RR ($cx - 12) ($cy - 21) 24 42 6))
    $g.FillPath((Brush $c), (RR ($cx - 5) ($cy - 15.5) 10 3.6 1.8))      # Dynamic Island
}
function G-Play($g, $c, $cx, $cy, $s = 1) { Soft-Polygon $g $c @(($cx - 11 * $s), ($cy - 17 * $s), ($cx - 11 * $s), ($cy + 17 * $s), ($cx + 17 * $s), $cy) (6 * $s) }
function G-Pause($g, $c, $cx, $cy, $s = 1) {
    $g.FillPath((Brush $c), (RR ($cx - 15 * $s) ($cy - 18 * $s) (10 * $s) (36 * $s) (3.5 * $s)))
    $g.FillPath((Brush $c), (RR ($cx + 5 * $s) ($cy - 18 * $s) (10 * $s) (36 * $s) (3.5 * $s)))
}
function G-Forward($g, $c, $cx, $cy, [int]$dir = 1) {
    foreach ($o in -13, 9) {
        $x0 = $cx + $dir * $o; $x1 = $cx + $dir * ($o + 19)
        Soft-Polygon $g $c @($x0, ($cy - 13), $x0, ($cy + 13), $x1, $cy) 5
    }
}
function G-Speaker($g, $c, $cx, $cy) {
    # haut-parleur plein : petit corps + pavillon
    $g.FillPath((Brush $c), (RR ($cx - 20) ($cy - 7) 10 14 2.5))
    Soft-Polygon $g $c @(($cx - 12), ($cy - 7), ($cx + 1), ($cy - 17), ($cx + 1), ($cy + 17), ($cx - 12), ($cy + 7)) 4
}
function G-Waves($g, $c, $cx, $cy, [int]$n = 2) {
    $pen = RoundPen $c 4.2
    $g.DrawArc($pen, ($cx - 6), ($cy - 9), 18, 18, -50, 100)
    if ($n -gt 1) { $g.DrawArc($pen, ($cx - 9), ($cy - 18), 36, 36, -50, 100) }
}
function G-Sign($g, $c, $cx, $cy, [bool]$plus) {
    $pen = RoundPen $c 4.5
    $g.DrawLine($pen, ($cx - 7), $cy, ($cx + 7), $cy)
    if ($plus) { $g.DrawLine($pen, $cx, ($cy - 7), $cx, ($cy + 7)) }
}
function G-Repeat($g, $c, $cx, $cy) {
    $pen = RoundPen $c 4.6
    $g.DrawArc($pen, ($cx - 16), ($cy - 16), 32, 32, 200, 130)
    $g.DrawArc($pen, ($cx - 16), ($cy - 16), 32, 32, 20, 130)
    # pointes de flèche
    Soft-Polygon $g $c @(($cx + 9), ($cy - 19), ($cx + 18), ($cy - 12), ($cx + 8), ($cy - 7)) 2.5
    Soft-Polygon $g $c @(($cx - 9), ($cy + 19), ($cx - 18), ($cy + 12), ($cx - 8), ($cy + 7)) 2.5
}
function G-Note($g, $c, $cx, $cy, $s = 1) {
    # double croche pleine
    $b = Brush $c
    $g.FillEllipse($b, ($cx - 20 * $s), ($cy + 6 * $s), (15 * $s), (12 * $s))
    $g.FillEllipse($b, ($cx + 5 * $s), ($cy + 1 * $s), (15 * $s), (12 * $s))
    $g.FillRectangle($b, ($cx - 8 * $s), ($cy - 20 * $s), (4 * $s), (32 * $s))
    $g.FillRectangle($b, ($cx + 17 * $s), ($cy - 25 * $s), (4 * $s), (32 * $s))
    Soft-Polygon $g $c @(($cx - 8 * $s), ($cy - 20 * $s), ($cx + 21 * $s), ($cy - 25 * $s), ($cx + 21 * $s), ($cy - 17 * $s), ($cx - 8 * $s), ($cy - 12 * $s)) (2 * $s)
}
function G-Slash($g, $c, $bg, $cx, $cy) {
    $g.DrawLine((RoundPen $bg 9), ($cx - 17), ($cy - 17), ($cx + 17), ($cy + 17))
    $g.DrawLine((RoundPen $c 4.5), ($cx - 17), ($cy - 17), ($cx + 17), ($cy + 17))
}

# ---------- Touche ----------
# $circle : couleur du bouton rond ($Bubble = éteint, couleur pleine = allumé) ou $null (pictogramme seul)
function Key([string]$name, [scriptblock]$draw, $circle, $glyphColor) {
    foreach ($s in 72, 144) {
        $bmp = New-Object System.Drawing.Bitmap $s, $s
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'
        $g.ScaleTransform($s / 144, $s / 144)
        # Fond : dégradé sombre façon iOS
        $bgb = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.PointF]::new(0, 0)), ([System.Drawing.PointF]::new(0, 144)), (C 255 46 46 50), (C 255 22 22 24)
        $g.FillRectangle($bgb, 0, 0, 144, 144)
        $cx = 72; $cy = 60
        if ($circle -ne $null) {
            $d = 84
            $g.FillEllipse((Brush $circle), ($cx - $d / 2), ($cy - $d / 2), $d, $d)
            if ($circle.A -eq 255) {
                # léger éclat en haut du bouton allumé
                $hl = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.PointF]::new(0, ($cy - 43))), ([System.Drawing.PointF]::new(0, ($cy + 43))), (C 60 255 255 255), (C 0 255 255 255)
                $blend = New-Object System.Drawing.Drawing2D.ColorBlend 3
                $blend.Colors = @((C 56 255 255 255), (C 0 255 255 255), (C 0 255 255 255)); $blend.Positions = @([single]0, [single]0.5, [single]1)
                $hl.InterpolationColors = $blend
                $g.FillEllipse($hl, ($cx - $d / 2), ($cy - $d / 2), $d, $d)
            }
        }
        & $draw $g $glyphColor $cx $cy
        $suffix = if ($s -eq 144) { "@2x" } else { "" }
        $bmp.Save((Join-Path $Out "$name$suffix.png")); $g.Dispose(); $bmp.Dispose()
    }
}

# Masque de remplissage (thème dynamique) : le plugin y applique la couleur de la pochette
function Mask-Key([string]$name, [scriptblock]$draw) {
    $bmp = New-Object System.Drawing.Bitmap 144, 144
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'; $g.Clear([System.Drawing.Color]::Transparent)
    & $draw $g $White 72 60
    $bmp.Save((Join-Path $Out "$name@2x.png")); $g.Dispose(); $bmp.Dispose()
}

# Icônes de la liste d'actions : pictogramme blanc seul, fond transparent
function Mono([string]$name, [scriptblock]$draw) {
    foreach ($s in 20, 40) {
        $bmp = New-Object System.Drawing.Bitmap $s, $s
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.SmoothingMode = 'AntiAlias'; $g.Clear([System.Drawing.Color]::Transparent)
        $g.ScaleTransform($s / 56, $s / 56)
        & $draw $g $White 28 28
        $suffix = if ($s -eq 40) { "@2x" } else { "" }
        $bmp.Save((Join-Path $Out "$name$suffix.png")); $g.Dispose(); $bmp.Dispose()
    }
}

$phone   = { param($g, $c, $x, $y) G-Phone $g $c $x $y }
$repeat  = { param($g, $c, $x, $y) G-Repeat $g $c $x $y }
$play    = { param($g, $c, $x, $y) G-Play $g $c ($x + 3) $y 1.25 }
$pause   = { param($g, $c, $x, $y) G-Pause $g $c $x $y 1.15 }
$next    = { param($g, $c, $x, $y) G-Forward $g $c $x $y 1 }
$prev    = { param($g, $c, $x, $y) G-Forward $g $c $x $y -1 }

# Connexion du téléphone
Key "key-off"      $phone  $Bubble $White
# Reconnexion automatique
Key "key-auto-off" $repeat $Bubble $White
# Lecture (pictogrammes seuls, grands, comme « À l'écoute »)
Key "key-play"      $play  $null $White
Key "key-next"      $next  $null $White
Key "key-prev"      $prev  $null $White
# Lecture/Pause avec barre de progression (pas de 5 %), comme l'écran verrouillé d'iOS
function Progress-Key([bool]$playing, [int]$pct) {
    return { param($g, $c, $x, $y)
        if ($playing) { G-Pause $g $c $x ($y - 12) 0.95 } else { G-Play $g $c ($x + 3) ($y - 12) 1.0 }
        $g.FillPath((Brush (C 70 255 255 255)), (RR 24 84 96 6 3))
        if ($pct -gt 0) { $g.FillPath((Brush $c), (RR 24 84 ([Math]::Max(6, 96 * $pct / 100)) 6 3)) }
    }.GetNewClosure()
}
# Pochette inconnue : carré dégradé gris et note, comme Apple Music
Key "key-cover-none" { param($g, $c, $x, $y)
    $tile = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.PointF]::new(0, 18)), ([System.Drawing.PointF]::new(0, 102)), (C 255 92 92 98), (C 255 58 58 62)
    $g.FillPath($tile, (RR 30 18 84 84 12))
    G-Note $g (C 200 255 255 255) $x $y 1.05
} $null $White
# Batterie : anneau de charge façon widget « Batteries » d'iOS (vert, rouge sous 20 %)
$Green = C 255 48 209 88
function Battery-Ring($level) {
    return { param($g, $c, $x, $y)
        $track = New-Object System.Drawing.Pen (C 46 255 255 255), 9
        $g.DrawEllipse($track, ($x - 38), ($y - 38), 76, 76)
        if ($level -gt 0) {
            $col = if ($level -le 20) { $Red } else { $Green }
            $pen = RoundPen $col 9
            $g.DrawArc($pen, ($x - 38), ($y - 38), 76, 76, -90, [Math]::Max(4, 360 * $level / 100))
        }
        G-Phone $g $c $x $y
    }.GetNewClosure()
}
Key "key-battery-off" (Battery-Ring 0) $null $Dim

# Siri : sphère dégradée multicolore + onde sonore (inspiration, pas le logo Apple)
function G-Wave($g, $c, $cx, $cy, $s = 1) {
    $pen = RoundPen $c (5 * $s)
    $hs = 6, 14, 22, 30, 22, 14, 6
    for ($i = 0; $i -lt $hs.Count; $i++) {
        $x = $cx + ($i - 3) * 8 * $s; $h = $hs[$i] * $s / 2
        $g.DrawLine($pen, $x, ($cy - $h), $x, ($cy + $h))
    }
}
function Siri-Orb([bool]$active, [bool]$dim) {
    return { param($g, $c, $x, $y)
        $d = if ($active) { 92 } else { 84 }
        $orb = New-Object System.Drawing.Drawing2D.GraphicsPath; $orb.AddEllipse(($x - $d / 2), ($y - $d / 2), $d, $d)
        if ($dim) { $g.FillPath((Brush (C 255 58 58 62)), $orb) }
        else {
            # fond bleu nuit, puis halos colorés qui se mélangent, découpés dans la sphère
            $g.FillPath((Brush (C 255 18 22 60)), $orb)
            $state = $g.Save(); $g.SetClip($orb)
            foreach ($blob in @(@(-14, -12, 70, (C 255 40 110 255)), @(16, -14, 62, (C 255 170 80 255)), @(12, 16, 64, (C 255 255 60 150)), @(-16, 14, 58, (C 255 40 210 255)))) {
                $bp = New-Object System.Drawing.Drawing2D.GraphicsPath; $r = $blob[2]
                $bp.AddEllipse(($x + $blob[0] - $r / 2), ($y + $blob[1] - $r / 2), $r, $r)
                $bb = New-Object System.Drawing.Drawing2D.PathGradientBrush $bp
                $bb.CenterColor = $blob[3]; $bb.SurroundColors = @([System.Drawing.Color]::FromArgb(0, $blob[3]))
                $g.FillPath($bb, $bp)
            }
            # reflet doux en haut
            $hl = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.PointF]::new(0, ($y - $d / 2))), ([System.Drawing.PointF]::new(0, $y)), (C 70 255 255 255), (C 0 255 255 255)
            $g.FillEllipse($hl, ($x - $d / 2 + 6), ($y - $d / 2 + 2), ($d - 12), ($d / 2))
            $g.Restore($state)
        }
        if ($active) { $g.DrawEllipse((RoundPen (C 200 255 255 255) 4), ($x - 48), ($y - 48), 96, 96) }
        G-Wave $g $c $x $y 1
    }.GetNewClosure()
}
Key "key-siri"     (Siri-Orb $false $false) $null $White

# Curseur de volume vertical façon Centre de contrôle iOS, réparti sur 3 touches empilées :
# haut = Volume +, milieu = Couper le son, bas = Volume −. Chaque touche dessine son tiers de la gélule,
# remplie de blanc (gris si muet) depuis le bas jusqu'au niveau du volume.
function Slider-Segment([string]$part, [int]$level, [bool]$muted, [bool]$off, [bool]$maskOnly = $false) {
    return { param($g, $c, $x, $y)
        $w = 64; $left = 72 - $w / 2
        # étendue de la gélule dans cette touche (les bouts arrondis sont en haut et en bas)
        switch ($part) { 'top' { $y0 = 14; $y1 = 144; $lo = 66.7; $hi = 100 } 'mid' { $y0 = 0; $y1 = 144; $lo = 33.3; $hi = 66.7 } default { $y0 = 0; $y1 = 130; $lo = 0; $hi = 33.3 } }
        $shape = New-Object System.Drawing.Drawing2D.GraphicsPath
        $r = $w / 2
        if ($part -eq 'top') { $shape.AddArc($left, $y0, $w, $w, 180, 180); $shape.AddLine(($left + $w), ($y0 + $r), ($left + $w), $y1); $shape.AddLine(($left + $w), $y1, $left, $y1) }
        elseif ($part -eq 'bot') { $shape.AddLine($left, $y0, ($left + $w), $y0); $shape.AddLine(($left + $w), $y0, ($left + $w), ($y1 - $r)); $shape.AddArc($left, ($y1 - $w), $w, $w, 0, 180) }
        else { $shape.AddRectangle([System.Drawing.RectangleF]::new($left, $y0, $w, ($y1 - $y0))) }
        $shape.CloseFigure()
        if (-not $maskOnly) { $g.FillPath((Brush (C 255 62 62 66)), $shape) }        # piste
        # remplissage : la part du niveau qui tombe dans ce tiers
        $frac = [Math]::Min(1.0, [Math]::Max(0.0, [double]($level - $lo) / ($hi - $lo)))  # 0.0/1.0 : sinon PowerShell arrondit en entier
        $fillTop = $y1 - ($y1 - $y0) * $frac
        if ($frac -gt 0 -and -not $off) {
            $state = $g.Save(); $g.SetClip($shape); $g.IntersectClip([System.Drawing.RectangleF]::new(0, $fillTop, 144, 144))
            $g.FillPath((Brush $(if ($muted) { C 255 128 128 134 } else { C 255 245 245 247 })), $shape)
            $g.Restore($state)
        }
        if ($maskOnly) { return }
        # pictogramme en deux tons : clair sur la piste, foncé sur le remplissage (comme iOS)
        $gy = switch ($part) { 'top' { 50 } 'mid' { 72 } default { 94 } }
        $cut = if ($off -or $frac -le 0) { 145 } else { $fillTop }
        $fillCol = if ($muted) { C 255 128 128 134 } else { C 255 245 245 247 }
        foreach ($zone in @(@{ top = 0; h = $cut; col = $(if ($off) { $Dim } else { $White }); bg = (C 255 62 62 66) },
                            @{ top = $cut; h = 145 - $cut; col = (C 255 40 40 44); bg = $fillCol })) {
            if ($zone.h -le 0) { continue }
            $st = $g.Save(); $g.SetClip([System.Drawing.RectangleF]::new(0, $zone.top, 144, $zone.h))
            switch ($part) {
                'top' { G-Sign $g $zone.col 72 $gy $true }
                'bot' { G-Sign $g $zone.col 72 $gy $false }
                default { if ($muted) { G-Speaker $g $zone.col 76 $gy; G-Slash $g $zone.col $zone.bg 72 $gy } else { G-Speaker $g $zone.col 72 $gy } }
            }
            $g.Restore($st)
        }
    }.GetNewClosure()
}
foreach ($part in 'top', 'mid', 'bot') {
    Key "key-slider-$part-off" (Slider-Segment $part 0 $false $true) $null $White
}

# Avancer / reculer (flèche circulaire, comme gobackward / goforward ; le pas dépend de l'app)
function G-Skip($g, $c, $cx, $cy, [int]$dir = 1) {
    $pen = RoundPen $c 6
    $r = 26
    if ($dir -gt 0) { $g.DrawArc($pen, ($cx - $r), ($cy - $r), (2 * $r), (2 * $r), -60, 300) } else { $g.DrawArc($pen, ($cx - $r), ($cy - $r), (2 * $r), (2 * $r), -120, -300) }
    # pointe de flèche au bout de l'arc, en haut
    $tx = $cx + $dir * 4
    Soft-Polygon $g $c @($tx, ($cy - $r - 11), $tx, ($cy - $r + 11), ($tx + $dir * 14), ($cy - $r)) 3
    # petit chevron au centre pour le sens
    $pen2 = RoundPen $c 6
    $g.DrawLine($pen2, ($cx - $dir * 5), ($cy - 9), ($cx + $dir * 5), $cy); $g.DrawLine($pen2, ($cx + $dir * 5), $cy, ($cx - $dir * 5), ($cy + 9))
}
$skipFwd  = { param($g, $c, $x, $y) G-Skip $g $c $x $y 1 }
$skipBack = { param($g, $c, $x, $y) G-Skip $g $c $x $y -1 }
Key "key-skip-fwd"      $skipFwd  $null $White
Key "key-skip-back"     $skipBack $null $White

# Barre de progression du morceau répartie sur 3 touches côte à côte (Reculer | Lecture | Avancer),
# comme l'écran verrouillé d'iOS : fine barre blanche sous les pictogrammes, temps écoulé / restant en titre.
$ProgLen = @{ left = 124; mid = 144; right = 124 }    # longueur de la barre dans chaque touche (bords arrondis aux extrémités)
function Prog-Segment([string]$part, [int]$pct, [string]$glyph, [bool]$maskOnly = $false) {
    return { param($g, $c, $x, $y)
        $by = 92; $bh = 8
        switch ($part) { 'left' { $x0 = 20; $x1 = 144; $off = 0 } 'mid' { $x0 = 0; $x1 = 144; $off = 124 } default { $x0 = 0; $x1 = 124; $off = 268 } }
        $shape = New-Object System.Drawing.Drawing2D.GraphicsPath
        if ($part -eq 'left') { $shape.AddArc($x0, $by, $bh, $bh, 90, 180); $shape.AddLine(($x0 + $bh / 2), $by, $x1, $by); $shape.AddLine($x1, ($by + $bh), ($x0 + $bh / 2), ($by + $bh)) }
        elseif ($part -eq 'right') { $shape.AddLine($x0, $by, ($x1 - $bh / 2), $by); $shape.AddArc(($x1 - $bh), $by, $bh, $bh, 270, 180); $shape.AddLine(($x1 - $bh / 2), ($by + $bh), $x0, ($by + $bh)) }
        else { $shape.AddRectangle([System.Drawing.RectangleF]::new($x0, $by, ($x1 - $x0), $bh)) }
        $shape.CloseFigure()
        if (-not $maskOnly) { $g.FillPath((Brush (C 70 255 255 255)), $shape) }
        $pos = 392.0 * $pct / 100.0 - $off
        $fill = [Math]::Min([double]($x1 - $x0), [Math]::Max(0.0, $pos))
        if ($fill -gt 0) {
            $st = $g.Save(); $g.SetClip($shape); $g.IntersectClip([System.Drawing.RectangleF]::new($x0, 0, $fill, 144))
            $g.FillPath((Brush $White), $shape); $g.Restore($st)
        }
        if ($maskOnly) { return }
        $gy = 50
        switch ($glyph) {
            'back'  { $st = $g.Save(); $g.TranslateTransform(72, $gy); $g.ScaleTransform(0.85, 0.85); G-Skip $g $c 0 0 -1; $g.Restore($st) }
            'fwd'   { $st = $g.Save(); $g.TranslateTransform(72, $gy); $g.ScaleTransform(0.85, 0.85); G-Skip $g $c 0 0 1; $g.Restore($st) }
            'pause' { G-Pause $g $c 72 $gy 0.95 }
            default { G-Play $g $c 75 $gy 1.0 }
        }
    }.GetNewClosure()
}

# Appel entrant : combiné (phone.fill), vert quand ça sonne, rouge pour refuser
function G-Handset($g, $c, $cx, $cy, [float]$angle = -45, [float]$s = 1) {
    # combiné vertical (dos à gauche, écouteur et micro tournés vers la droite), puis pivoté
    $st = $g.Save()
    $g.TranslateTransform($cx, $cy); $g.RotateTransform($angle); $g.ScaleTransform($s, $s); $g.TranslateTransform(-8, 0)
    $g.DrawArc((RoundPen $c 12), -4, -26, 52, 52, 128, 104)       # dos courbé
    $g.FillPath((Brush $c), (RR 0 -31 24 15 7))                     # écouteur
    $g.FillPath((Brush $c), (RR 0 16 24 15 7))                      # micro
    $g.Restore($st)
}
$Green = C 255 48 209 88
$handset = { param($g, $c, $x, $y) G-Handset $g $c ($x - 3) ($y + 3) -45 0.85 }
$hangup  = { param($g, $c, $x, $y) G-Handset $g $c $x ($y - 6) 90 0.85 }
$ringing = { param($g, $c, $x, $y) G-Handset $g $c ($x - 7) ($y + 6) -45 0.75; $st = $g.Save(); $g.TranslateTransform(($x + 2), ($y - 4)); $g.RotateTransform(-45); G-Waves $g $c 0 0 2; $g.Restore($st) }
Key "key-call-idle"    $handset $Bubble $White


Mono "action-toggle"  { param($g, $c, $x, $y) G-Phone $g $c $x $y }
Mono "action-auto"    { param($g, $c, $x, $y) G-Repeat $g $c $x $y }
Mono "action-play"    { param($g, $c, $x, $y) G-Play $g $c ($x + 2) $y 0.85 }
Mono "action-cover"   { param($g, $c, $x, $y) $g.DrawPath((RoundPen $c 3.5), (RR ($x - 19) ($y - 19) 38 38 7)); G-Note $g $c $x ($y + 1) 0.6 }
Mono "action-battery" { param($g, $c, $x, $y) $g.DrawPath((RoundPen $c 3.5), (RR ($x - 18) ($y - 10) 32 20 5)); $g.FillPath((Brush $c), (RR ($x + 16) ($y - 4) 4 8 1.5)); $g.FillPath((Brush $c), (RR ($x - 13) ($y - 5) 18 10 2)) }
Mono "action-siri"    { param($g, $c, $x, $y) G-Wave $g $c $x $y 0.75 }
Mono "action-next"    { param($g, $c, $x, $y) G-Forward $g $c $x $y 1 }
Mono "action-prev"    { param($g, $c, $x, $y) G-Forward $g $c $x $y -1 }
Mono "action-skipfwd"  { param($g, $c, $x, $y) G-Skip $g $c $x $y 1 }
Mono "action-skipback" { param($g, $c, $x, $y) G-Skip $g $c $x $y -1 }
Mono "action-call"     { param($g, $c, $x, $y) G-Handset $g $c ($x - 2) ($y + 2) -45 0.75 }
Mono "action-volup"  { param($g, $c, $x, $y) G-Speaker $g $c ($x - 3) $y; G-Sign $g $c ($x + 15) $y $true }
Mono "action-voldown" { param($g, $c, $x, $y) G-Speaker $g $c ($x - 3) $y; G-Sign $g $c ($x + 15) $y $false }
Mono "action-mute"    { param($g, $c, $x, $y) G-Speaker $g $c ($x - 3) $y; G-Slash $g $c ([System.Drawing.Color]::Transparent) $x $y }

# ---------- Logo Ondes : icône du plugin, touche « panneau », catégorie ----------
$assets = Join-Path $PSScriptRoot "..\assets"
Copy-Item (Join-Path $assets "Ondes-72.png") (Join-Path $Out "plugin.png") -Force
Copy-Item (Join-Path $assets "Ondes-144.png") (Join-Path $Out "plugin@2x.png") -Force
Key "key-panel" { param($g, $c, $x, $y)
    $logo = [System.Drawing.Image]::FromFile((Join-Path $assets "Ondes-256.png"))
    $g.InterpolationMode = 'HighQualityBicubic'; $g.DrawImage($logo, ($x - 40), ($y - 40), 80, 80); $logo.Dispose()
} $null $White
foreach ($s in 28, 56) {
    $bmp = New-Object System.Drawing.Bitmap $s, $s; $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'; $g.Clear([System.Drawing.Color]::Transparent); $g.ScaleTransform($s / 256, $s / 256)
    $pen = RoundPen $White 22
    $g.DrawPath($pen, (RR 30 30 92 196 26)); $g.FillEllipse((Brush $White), 66, 180, 20, 20)
    $g.DrawArc($pen, 70, 76, 104, 104, -45, 90); $g.DrawArc($pen, 26, 32, 192, 192, -45, 90)
    $suffix = if ($s -eq 56) { "@2x" } else { "" }
    $bmp.Save((Join-Path $Out "category$suffix.png")); $g.Dispose(); $bmp.Dispose()
}
Copy-Item (Join-Path $Out "category.png") (Join-Path $Out "action-panel.png") -Force
Copy-Item (Join-Path $Out "category@2x.png") (Join-Path $Out "action-panel@2x.png") -Force

Write-Output "Images générées dans $Out"
