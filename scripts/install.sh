#!/usr/bin/env bash
# NexoraVault – Installation und Update mit einem Befehl.
#
#   curl -fsSL https://github.com/nexorahost/nexoravault/releases/latest/download/install.sh | sudo bash -s -- --domain vault.example.com
#
# Optionen:
#   --domain NAME     Adresse, unter der NexoraVault erreichbar sein soll (HTTPS per Let's Encrypt über Caddy)
#   --no-caddy        Keinen Webserver einrichten (eigener Reverse-Proxy) – hört dann auf 127.0.0.1:8090
#   --version X.Y.Z   Bestimmte Version statt der neuesten
#   --encrypt         Dokumente verschlüsselt speichern (Standard, ohne Rückfrage)
#   --no-encrypt      Dokumente unverschlüsselt speichern (wie Paperless, ohne Rückfrage)
#   --scanner-share   Scanner-Ordner als Windows-Netzwerkordner (SMB) freigeben – nur fürs Heimnetz
#   --scanner-share-off  Diese Freigabe wieder entfernen
#
# Verschlüsselung später umstellen: sudo -u nexoravault nexoravault encryption on|off
#
# Erneut ausführen = Update. Daten, Schlüssel und Einstellungen bleiben erhalten.
set -euo pipefail

REPO="nexorahost/nexoravault"
DOMAIN=""
CADDY=1
VERSION="latest"
PORT=8090
ENCRYPT=""
SHARE=""

while [ $# -gt 0 ]; do
  case "$1" in
    --domain) DOMAIN="${2:-}"; shift 2 ;;
    --no-caddy) CADDY=0; shift ;;
    --version) VERSION="${2:-}"; shift 2 ;;
    --encrypt) ENCRYPT=1; shift ;;
    --no-encrypt) ENCRYPT=0; shift ;;
    --scanner-share) SHARE=1; shift ;;
    --scanner-share-off) SHARE=0; shift ;;
    -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
    *) echo "Unbekannte Option: $1" >&2; exit 1 ;;
  esac
done

say() { printf '\033[1;35m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31mFehler:\033[0m %s\n' "$*" >&2; exit 1; }

[ "$(id -u)" -eq 0 ] || die "Bitte als root ausführen (sudo)."
command -v apt-get >/dev/null || die "Unterstützt werden Debian 12+ und Ubuntu 22.04+."
case "$(uname -m)" in
  x86_64) ARCH=amd64 ;;
  aarch64|arm64) ARCH=arm64 ;;
  *) die "Nicht unterstützte Architektur: $(uname -m)" ;;
esac

ENV_FILE=/etc/nexoravault/nexoravault.env
UPDATE=0
[ -x /usr/local/bin/nexoravault ] && UPDATE=1

if [ "$UPDATE" -eq 0 ] && [ -z "$DOMAIN" ] && [ "$CADDY" -eq 1 ]; then
  if [ -t 0 ] || [ -r /dev/tty ]; then
    read -rp "Unter welcher Adresse soll NexoraVault erreichbar sein (z. B. vault.example.com)? " DOMAIN </dev/tty || true
  fi
  [ -n "$DOMAIN" ] || die "Bitte --domain angeben (oder --no-caddy für einen eigenen Reverse-Proxy)."
fi
if [ -n "$DOMAIN" ]; then
  [[ "$DOMAIN" =~ ^[A-Za-z0-9.-]+$ ]] || die "Ungültige Domain: $DOMAIN"
fi

# Speicherart – nur bei der Erstinstallation (danach: nexoravault encryption on|off)
if [ ! -f "$ENV_FILE" ] && [ -z "$ENCRYPT" ]; then
  ENCRYPT=1
  if [ -t 0 ] || [ -r /dev/tty ]; then
    cat <<'TXT'

Wie sollen deine Dokumente gespeichert werden?

  1) Verschlüsselt (empfohlen)
     Dateien und Datenbank sind ohne Schlüssel unlesbar – auch für den Hoster
     oder wer ein Backup erbeutet. Den Schlüssel musst du sicher aufbewahren.

  2) Unverschlüsselt
     Dateien liegen unverschlüsselt auf der Platte (wie bei Paperless).
     Nur sinnvoll, wenn die Festplatte selbst schon verschlüsselt ist.

Später umstellbar. Export als normale PDFs geht in beiden Fällen jederzeit.
TXT
    CHOICE=""
    read -rp "Auswahl [1]: " CHOICE </dev/tty || true
    [ "$CHOICE" = "2" ] && ENCRYPT=0
    echo
  fi
fi

say "Pakete installieren (Texterkennung, Vorschaubilder)"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
# Kleine Geräte (unter 2 GB Arbeitsspeicher, z. B. Raspberry Pi oder kleine NAS/VPS): ohne ocrmypdf
# (bringt Python und Ghostscript mit). NexoraVault erkennt Text dann direkt mit tesseract –
# genauso gut auffindbar, nur ohne zusätzliches „durchsuchbares PDF“.
MEM_MB=$(awk '/^MemTotal:/ {print int($2/1024)}' /proc/meminfo 2>/dev/null || echo 0)
OCR_PKGS="ocrmypdf"
if [ "${MEM_MB:-0}" -gt 0 ] && [ "$MEM_MB" -lt 2048 ]; then
  OCR_PKGS=""
  say "Wenig Arbeitsspeicher (${MEM_MB} MB) – schlanke Texterkennung ohne ocrmypdf"
fi
apt-get install -y -qq curl ca-certificates tar $OCR_PKGS tesseract-ocr tesseract-ocr-deu tesseract-ocr-eng poppler-utils >/dev/null

if [ "$CADDY" -eq 1 ] && ! command -v caddy >/dev/null; then
  say "Caddy (Webserver mit automatischem HTTPS) installieren"
  apt-get install -y -qq debian-keyring debian-archive-keyring apt-transport-https gnupg >/dev/null
  curl -fsSL 'https://dl.cloudsmith.io/public/caddy/stable/gpg.key' | gpg --dearmor --yes -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
  curl -fsSL 'https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt' > /etc/apt/sources.list.d/caddy-stable.list
  apt-get update -qq
  apt-get install -y -qq caddy >/dev/null
fi

if [ "$VERSION" = "latest" ]; then
  BASE="https://github.com/$REPO/releases/latest/download"
else
  BASE="https://github.com/$REPO/releases/download/v${VERSION#v}"
fi
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
PKG="nexoravault-linux-$ARCH.tar.gz"
say "NexoraVault herunterladen ($ARCH)"
curl -fsSL "$BASE/$PKG" -o "$TMP/$PKG" || die "Download fehlgeschlagen: $BASE/$PKG"
curl -fsSL "$BASE/SHA256SUMS" -o "$TMP/SHA256SUMS" || die "Prüfsummen nicht gefunden"
(cd "$TMP" && grep " $PKG\$" SHA256SUMS | sha256sum -c --quiet -) || die "Prüfsumme stimmt nicht – Download beschädigt oder manipuliert"
tar -xzf "$TMP/$PKG" -C "$TMP"
install -m 0755 "$TMP/nexoravault" /usr/local/bin/nexoravault.new
mv -f /usr/local/bin/nexoravault.new /usr/local/bin/nexoravault

if ! id nexoravault >/dev/null 2>&1; then
  useradd --system --home /var/lib/nexoravault --shell /usr/sbin/nologin nexoravault
fi
install -d -m 0700 -o nexoravault -g nexoravault /var/lib/nexoravault
# Einstellungen und Schlüssel gehören root – der Dienst darf sie lesen, aber nicht ändern.
install -d -m 0750 -o root -g nexoravault /etc/nexoravault
KEY_FILE=/etc/nexoravault/key
if [ ! -s "$KEY_FILE" ]; then
  (umask 077 && od -An -tx1 -N32 /dev/urandom | tr -d ' \n' > "$KEY_FILE")
  [ "$(wc -c < "$KEY_FILE")" -eq 64 ] || die "Schlüssel konnte nicht erzeugt werden"
fi
chown nexoravault:nexoravault "$KEY_FILE"
chmod 0400 "$KEY_FILE"

if [ ! -f "$ENV_FILE" ]; then
  URL="http://127.0.0.1:$PORT"
  [ -n "$DOMAIN" ] && URL="https://$DOMAIN"
  cat > "$ENV_FILE" <<EOF
# NexoraVault – Einstellungen. Nach Änderungen: systemctl restart nexoravault
NV_LISTEN=127.0.0.1:$PORT
NV_PUBLIC_URL=$URL
NV_DATA_DIR=/var/lib/nexoravault
NV_KEY_FILE=/etc/nexoravault/key
# Maximale Dateigröße beim Hochladen (MB)
NV_MAX_UPLOAD_MB=100
# Sprachen der Texterkennung (tesseract-ocr-<sprache> muss installiert sein)
NV_OCR_LANGUAGES=deu+eng
# Speicherart bei der Einrichtung. Nachträglich umstellen: sudo -u nexoravault nexoravault encryption on|off
NV_ENCRYPTION=$([ "${ENCRYPT:-1}" = "0" ] && echo false || echo true)
# Läuft später ein HTTPS-Proxy davor: NV_PUBLIC_URL auf https://… ändern (sonst keine sicheren Cookies)
EOF
fi
chown root:nexoravault "$ENV_FILE"
chmod 0640 "$ENV_FILE"

cat > /etc/systemd/system/nexoravault.service <<'EOF'
[Unit]
Description=NexoraVault – Dokumente, Verträge und Fristen
After=network-online.target
Wants=network-online.target

[Service]
User=nexoravault
Group=nexoravault
EnvironmentFile=/etc/nexoravault/nexoravault.env
ExecStart=/usr/local/bin/nexoravault
Restart=on-failure
RestartSec=3
# Härtung: nur das Datenverzeichnis ist beschreibbar, Schlüssel und Einstellungen nur lesbar.
# Entschlüsselte Zwischenkopien (Texterkennung) liegen im privaten /tmp und verschwinden beim Stoppen.
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectKernelLogs=true
ProtectControlGroups=true
ProtectClock=true
ProtectHostname=true
ProtectProc=invisible
RestrictSUIDSGID=true
RestrictNamespaces=true
RestrictRealtime=true
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6
LockPersonality=true
CapabilityBoundingSet=
AmbientCapabilities=
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM
TasksMax=512
ReadWritePaths=/var/lib/nexoravault
UMask=0077

[Install]
WantedBy=multi-user.target
EOF

# Update per Knopfdruck aus der Weboberfläche: Der Dienst legt nur eine Anfrage-Datei ab,
# systemd startet daraufhin dieses Skript als root. Es installiert ausschließlich eine NEUERE,
# offizielle Version aus den GitHub-Releases (Prüfsummen werden kontrolliert).
install -d -m 0755 /usr/local/lib/nexoravault
cat > /usr/local/lib/nexoravault/update.sh <<'UPDATE_SH'
#!/bin/bash
set -uo pipefail
DATA=/var/lib/nexoravault
REQ="$DATA/update-request"
STATUS="$DATA/update-status"
LOG="$DATA/update.log"
[ -f "$REQ" ] || exit 0
WANT="$(head -c 32 "$REQ" | tr -cd '0-9.')"
rm -f "$REQ"
status() { printf '%s\n' "$*" > "$STATUS.tmp" && chown nexoravault:nexoravault "$STATUS.tmp" && chmod 0600 "$STATUS.tmp" && mv -f "$STATUS.tmp" "$STATUS"; }
[[ "$WANT" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { status "failed Ungültige Version"; exit 1; }
CUR="$(/usr/local/bin/nexoravault version 2>/dev/null | grep -o '[0-9]*\.[0-9]*\.[0-9]*' | head -1)"
if [ "$CUR" = "$WANT" ] || [ "$(printf '%s\n%s\n' "$CUR" "$WANT" | sort -V | tail -1)" != "$WANT" ]; then
  status "failed Version $WANT ist nicht neuer als $CUR"; exit 1
fi
status "running $WANT"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
BASE="https://github.com/nexorahost/nexoravault/releases/download/v$WANT"
: > "$LOG"; chown nexoravault:nexoravault "$LOG"; chmod 0600 "$LOG"
if curl -fsSL "$BASE/install.sh" -o "$TMP/install.sh" >>"$LOG" 2>&1 \
  && curl -fsSL "$BASE/SHA256SUMS" -o "$TMP/SHA256SUMS" >>"$LOG" 2>&1 \
  && (cd "$TMP" && grep ' install.sh$' SHA256SUMS | sha256sum -c --quiet -) >>"$LOG" 2>&1 \
  && bash "$TMP/install.sh" --version "$WANT" </dev/null >>"$LOG" 2>&1; then
  status "done $WANT"
else
  status "failed Update auf $WANT fehlgeschlagen – die bisherige Version läuft weiter"
fi
UPDATE_SH
chmod 0755 /usr/local/lib/nexoravault/update.sh
cat > /etc/systemd/system/nexoravault-update.service <<'UNIT'
[Unit]
Description=NexoraVault – Update installieren (aus der Weboberfläche angestoßen)

[Service]
Type=oneshot
ExecStart=/usr/local/lib/nexoravault/update.sh
TimeoutStartSec=30min
UNIT
cat > /etc/systemd/system/nexoravault-update.path <<'UNIT'
[Unit]
Description=NexoraVault – auf Update-Anfragen aus der Weboberfläche warten

[Path]
PathExists=/var/lib/nexoravault/update-request
Unit=nexoravault-update.service

[Install]
WantedBy=multi-user.target
UNIT

if [ "$CADDY" -eq 1 ] && [ -n "$DOMAIN" ]; then
  say "HTTPS für $DOMAIN einrichten"
  mkdir -p /etc/caddy/sites
  cat > /etc/caddy/sites/nexoravault.caddy <<EOF
$DOMAIN {
	encode zstd gzip
	request_body {
		max_size 1GB
	}
	reverse_proxy 127.0.0.1:$PORT {
		header_up X-Real-IP {remote_host}
	}
}
EOF
  grep -q 'import /etc/caddy/sites/\*' /etc/caddy/Caddyfile 2>/dev/null || printf '\nimport /etc/caddy/sites/*\n' >> /etc/caddy/Caddyfile
  # Standard-Seite von Caddy (Port 80) abschalten, falls noch aktiv
  sed -i 's/^:80 {/# :80 {/' /etc/caddy/Caddyfile 2>/dev/null || true
  caddy validate --config /etc/caddy/Caddyfile >/dev/null 2>&1 || die "Caddy-Konfiguration ungültig – bitte /etc/caddy/Caddyfile prüfen"
  systemctl enable --now caddy >/dev/null 2>&1
  systemctl reload caddy
fi

systemctl daemon-reload
systemctl enable --now nexoravault-update.path >/dev/null 2>&1 || true
systemctl enable nexoravault >/dev/null 2>&1
systemctl restart nexoravault
sleep 2
systemctl is-active --quiet nexoravault || die "Dienst startet nicht – siehe: journalctl -u nexoravault -n 50"

# ---------------------------------------------------------------- Scanner-Ordner (SMB)
SCAN_DIR=/var/lib/nexoravault/scanner
SHARE_CONF=/etc/samba/nexoravault-scanner.conf
SHARE_INFO=/etc/nexoravault/scanner-share.txt
if [ "$SHARE" = "1" ]; then
  say "Scanner-Ordner als Netzwerkordner freigeben (SMB)"
  apt-get install -y -qq samba >/dev/null
  install -d -m 2770 -o nexoravault -g nexoravault "$SCAN_DIR"
  # Eigener Anmeldename nur für die Freigabe – kein Login am Server möglich
  id nvscan >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin nvscan
  if [ -s "$SHARE_INFO" ]; then
    SHARE_PW="$(sed -n 's/^Passwort: //p' "$SHARE_INFO")"
  fi
  if [ -z "${SHARE_PW:-}" ]; then
    SHARE_PW="$(tr -dc 'A-Za-z0-9' </dev/urandom | head -c 16)"
  fi
  printf '%s\n%s\n' "$SHARE_PW" "$SHARE_PW" | smbpasswd -s -a nvscan >/dev/null
  smbpasswd -e nvscan >/dev/null
  cat > "$SHARE_CONF" <<'SMB'
# NexoraVault: Scanner-Ordner (eingerichtet von install.sh --scanner-share)
[scanner]
   comment = NexoraVault Scanner-Ordner
   path = /var/lib/nexoravault/scanner
   valid users = nvscan
   force user = nexoravault
   force group = nexoravault
   read only = no
   browseable = yes
   create mask = 0660
   directory mask = 2770
   veto files = /.*/
   # Keine Verknüpfungen (Symlinks) – niemand kommt so aus dem Ordner heraus
   follow symlinks = no
   wide links = no
   # Verschlüsselt übertragen, wenn das Gerät es kann (ältere Scanner können es oft nicht)
   smb encrypt = if_required
   # Nur aus dem Heimnetz – nie aus dem Internet
   hosts allow = 127. 10. 172.16.0.0/12 192.168. 100.64.0.0/10 fd00::/8 fe80::/10
   hosts deny = ALL
SMB
  grep -qF "include = $SHARE_CONF" /etc/samba/smb.conf || printf '\ninclude = %s\n' "$SHARE_CONF" >> /etc/samba/smb.conf
  testparm -s >/dev/null 2>&1 || die "Samba-Einstellungen fehlerhaft – siehe: testparm -s"
  systemctl enable --now smbd >/dev/null 2>&1 || true
  systemctl restart smbd
  umask 077
  printf 'Netzwerkordner: \\\\%s\\scanner\nBenutzer: nvscan\nPasswort: %s\n' "$(hostname)" "$SHARE_PW" > "$SHARE_INFO"
  chmod 0600 "$SHARE_INFO"
elif [ "$SHARE" = "0" ]; then
  say "Netzwerkfreigabe des Scanner-Ordners entfernen"
  if [ -f /etc/samba/smb.conf ]; then
    sed -i "\#^include = $SHARE_CONF\$#d" /etc/samba/smb.conf
    rm -f "$SHARE_CONF"
    systemctl reload smbd >/dev/null 2>&1 || true
  fi
  rm -f "$SHARE_INFO"
fi

VER="$(/usr/local/bin/nexoravault version 2>/dev/null || echo '?')"
URL="$(grep '^NV_PUBLIC_URL=' "$ENV_FILE" | cut -d= -f2-)"
echo
if [ "$UPDATE" -eq 1 ]; then
  say "Update fertig: $VER"
else
  say "Fertig! $VER läuft."
  echo
  echo "  Öffne $URL und lege dein Konto an."
  CODE="$(cat /var/lib/nexoravault/setup-code 2>/dev/null || true)"
  if [ -n "$CODE" ]; then
    echo "  Einrichtungscode: $CODE"
    echo "  (Nur wer diesen Code kennt, kann das erste Konto anlegen.)"
  fi
  echo
  if [ "${ENCRYPT:-1}" = "0" ]; then
    echo "  Verschlüsselung: AUS – Dokumente liegen unverschlüsselt in /var/lib/nexoravault."
    echo "  Einschalten: systemctl stop nexoravault && sudo -u nexoravault nexoravault encryption on"
  else
    echo "  Verschlüsselung: AN"
    echo "  WICHTIG: Sichere den Schlüssel /etc/nexoravault/key an einem anderen Ort"
    echo "  (oder nach der Anmeldung unter Einstellungen → Sicherheit herunterladen)."
    echo "  Ohne ihn lassen sich die verschlüsselten Dokumente nicht wiederherstellen."
  fi
  echo
  echo "  Sicherung: /var/lib/nexoravault + /etc/nexoravault/key"
  echo "  Update:    Einstellungen → Über → Update (oder diesen Befehl erneut ausführen)"
fi
if [ "$SHARE" = "1" ]; then
  echo
  say "Scanner-Ordner ist freigegeben"
  sed 's/^/  /' "$SHARE_INFO"
  echo "  (gespeichert in $SHARE_INFO)"
  echo "  Im Scanner als Ziel eintragen: \\\\<IP-Adresse des Servers>\\scanner\\<dein Unterordner>"
  echo "  Den Unterordner und den Bereich wählt jede Person unter Einstellungen → Scanner-Ordner."
  echo "  Firewall: Port 445 (SMB) nur im Heimnetz öffnen, nie ins Internet."
fi
