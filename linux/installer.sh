#!/bin/sh
# Installe Ondes pour l'utilisateur courant, sans droits d'administrateur.
#   ./installer.sh             installe ou met à jour
#   ./installer.sh --retirer   retire Ondes (les réglages restent dans ~/.config/ondes)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
bin=$HOME/.local/bin/ondes
entry=$data/applications/ondes.desktop
icon=$data/icons/hicolor/128x128/apps/ondes.png

if [ "${1:-}" = --retirer ]; then
    rm -f "$bin" "$entry" "$icon" "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/ondes.desktop"
    echo "Ondes est retiré. Quittez-le depuis sa fenêtre s'il tourne encore."
    exit 0
fi

mkdir -p "$(dirname "$bin")" "$(dirname "$entry")" "$(dirname "$icon")"
cp "$here/ondes" "$bin.new" # puis renommé : un Ondes en cours ne bloque pas la mise à jour
chmod 755 "$bin.new"
mv -f "$bin.new" "$bin"
cp "$here/ondes.png" "$icon"
cat > "$entry" <<EOF
[Desktop Entry]
Type=Application
Name=Ondes
Comment=Le son de votre téléphone sur votre PC
Exec="$bin"
Icon=ondes
Terminal=false
Categories=AudioVideo;Audio;
StartupWMClass=ondes
EOF
echo "Ondes est installé : ouvrez-le depuis le menu des applications, ou lancez $bin"
