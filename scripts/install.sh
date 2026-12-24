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
#
# Domain später hinzufügen oder ändern: sudo nexoravault-domain vault.example.com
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

while [ $# -gt 0 ]; do
  case "$1" in
    --domain) DOMAIN="${2:-}"; shift 2 ;;
    --no-caddy) CADDY=0; shift ;;
    --version) VERSION="${2:-}"; shift 2 ;;
    --encrypt) ENCRYPT=1; shift ;;
    --no-encrypt) ENCRYPT=0; shift ;;
    --scanner-share) echo "Der Scanner-Ordner wurde in 0.2.6 entfernt (sicherer). Scanner lieber per E-Mail an ein Postfach mit E-Mail-Import senden lassen." >&2; exit 1 ;;
    --scanner-share-off) shift ;;  # alte Option: Aufräumen passiert jetzt automatisch
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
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
    read -rp "Unter welcher Domain soll NexoraVault erreichbar sein (z. B. vault.example.com, leer = später)? " DOMAIN </dev/tty || true
  fi
fi
if [ -n "$DOMAIN" ]; then
  DOMAIN="${DOMAIN#https://}"; DOMAIN="${DOMAIN#http://}"; DOMAIN="${DOMAIN%/}"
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
  URL="http://127.0.0.1:$PORT"  # eine Domain trägt nexoravault-domain ein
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
# Domain später hinzufügen oder ändern: sudo nexoravault-domain vault.example.com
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
# Geht einem Hilfsprogramm (Texterkennung) der Speicher aus, läuft der Dienst selbst weiter
OOMPolicy=continue
ReadWritePaths=/var/lib/nexoravault
UMask=0077

[Install]
WantedBy=multi-user.target
EOF

# Update per Knopfdruck aus der Weboberfläche: Der Dienst legt nur eine Anfrage-Datei ab,
# systemd startet daraufhin dieses Skript als root. Es installiert ausschließlich eine NEUERE,
# offizielle Version aus den GitHub-Releases (Prüfsummen werden kontrolliert).
install -d -m 0755 /usr/local/lib/nexoravault
# Rückmeldung (Status, Protokoll) schreibt root nur in einen eigenen Ordner, der root gehört –
# nie in den Datenordner des Dienstes: dort könnte ein Symlink root auf fremde Dateien umlenken.
install -d -m 0755 -o root -g root /var/lib/nexoravault-update
cat > /usr/local/lib/nexoravault/update.sh <<'UPDATE_SH'
#!/bin/bash
set -uo pipefail
DATA=/var/lib/nexoravault
OUT=/var/lib/nexoravault-update
REQ="$DATA/update-request"
STATUS="$OUT/status"
LOG="$OUT/update.log"
[ -f "$REQ" ] || exit 0
if [ -L "$REQ" ]; then rm -f "$REQ"; exit 1; fi
WANT="$(head -c 32 "$REQ" | tr -cd '0-9.')"
rm -f "$REQ"
install -d -m 0755 -o root -g root "$OUT"
status() { local t; t="$(mktemp "$OUT/.status.XXXXXX")" && printf '%s\n' "$*" > "$t" && chmod 0644 "$t" && mv -f "$t" "$STATUS"; }
[[ "$WANT" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { status "failed Ungültige Version"; exit 1; }
CUR="$(/usr/local/bin/nexoravault version 2>/dev/null | grep -o '[0-9]*\.[0-9]*\.[0-9]*' | head -1)"
if [ "$CUR" = "$WANT" ] || [ "$(printf '%s\n%s\n' "$CUR" "$WANT" | sort -V | tail -1)" != "$WANT" ]; then
  status "failed Version $WANT ist nicht neuer als $CUR"; exit 1
fi
status "running $WANT"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
BASE="https://github.com/nexorahost/nexoravault/releases/download/v$WANT"
: > "$LOG"; chmod 0644 "$LOG"
if curl -fsSL "$BASE/install.sh" -o "$TMP/install.sh" >>"$LOG" 2>&1 \
  && curl -fsSL "$BASE/SHA256SUMS" -o "$TMP/SHA256SUMS" >>"$LOG" 2>&1 \
  && (cd "$TMP" && grep ' install.sh$' SHA256SUMS | sha256sum -c --quiet -) >>"$LOG" 2>&1 \
  && bash "$TMP/install.sh" --version "$WANT" </dev/null >>"$LOG" 2>&1; then
  status "done $WANT"
elif systemctl is-active --quiet nexoravault; then
  status "failed Update auf $WANT fehlgeschlagen – NexoraVault läuft weiter"
else
  status "failed Update auf $WANT fehlgeschlagen – NexoraVault läuft nicht. Auf dem Server nachsehen: journalctl -u nexoravault -n 50"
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

# Domain einrichten oder später ändern – ein eigener Befehl, den auch dieses Skript benutzt.
cat > /usr/local/sbin/nexoravault-domain <<'DOMAIN_SH'
#!/bin/bash
# NexoraVault – Domain nachträglich hinzufügen oder ändern.
#
#   sudo nexoravault-domain vault.example.com              HTTPS mit Caddy einrichten
#   sudo nexoravault-domain vault.example.com --no-caddy   nur die Adresse eintragen (eigener Reverse-Proxy)
set -euo pipefail
export LC_ALL=C  # sonst gelten Umlaute je nach Spracheinstellung als a-z
say() { printf '\033[1;35m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mHinweis:\033[0m %s\n' "$*"; }
die() { printf '\033[1;31mFehler:\033[0m %s\n' "$*" >&2; exit 1; }

ENV_FILE=/etc/nexoravault/nexoravault.env
CADDYFILE=/etc/caddy/Caddyfile
SITE=/etc/caddy/sites/nexoravault.caddy
DOMAIN=""
CADDY=1
for a in "$@"; do
  case "$a" in
    --no-caddy) CADDY=0 ;;
    -h|--help) sed -n '2,5p' "$0"; exit 0 ;;
    -*) die "Unbekannte Option: $a" ;;
    *) [ -z "$DOMAIN" ] || die "Bitte nur eine Domain angeben."; DOMAIN="$a" ;;
  esac
done
[ -n "$DOMAIN" ] || die "Bitte die Domain angeben, z. B.: sudo nexoravault-domain vault.example.com"
[ "$(id -u)" -eq 0 ] || die "Bitte als root ausführen (sudo)."
[ -f "$ENV_FILE" ] || die "NexoraVault ist hier nicht installiert ($ENV_FILE fehlt)."
DOMAIN="${DOMAIN,,}"; DOMAIN="${DOMAIN#https://}"; DOMAIN="${DOMAIN#http://}"; DOMAIN="${DOMAIN%/}"
LABEL='[a-z0-9]([a-z0-9-]*[a-z0-9])?'
if ! [[ "$DOMAIN" =~ ^($LABEL\.)+$LABEL$ ]] || [[ "$DOMAIN" =~ ^[0-9.]+$ ]]; then
  die "Ungültige Domain: $DOMAIN (Beispiel: vault.example.com – ohne Port und Pfad, Umlaute als xn--…)"
fi

LISTEN="$(sed -n 's/^NV_LISTEN=//p' "$ENV_FILE" | tail -n 1)"
LISTEN="${LISTEN:-127.0.0.1:8090}"
case "$LISTEN" in
  0.0.0.0:*|\[::\]:*) UPSTREAM="127.0.0.1:${LISTEN##*:}" ;;
  *) UPSTREAM="$LISTEN" ;;
esac

if [ "$CADDY" -eq 1 ]; then
  # Läuft schon ein anderer Webserver, würde Caddy nicht starten – dann lieber nichts anfassen.
  OTHER="$(ss -Hltnp '( sport = :80 or sport = :443 )' 2>/dev/null | grep -o '(("[^"]*"' | cut -d'"' -f2 | grep -vx caddy | sort -u | tr '\n' ' ' || true)"
  if [ -n "$OTHER" ]; then
    die "Port 80/443 ist schon belegt (${OTHER% }). Richte dort einen Reverse-Proxy auf $UPSTREAM ein und starte dann: sudo nexoravault-domain $DOMAIN --no-caddy"
  fi
  getent ahosts "$DOMAIN" >/dev/null || warn "$DOMAIN zeigt noch auf keinen Server. Lege beim Domain-Anbieter einen A-Eintrag auf die IP dieses Servers an – das Zertifikat kommt danach von selbst."

  if ! command -v caddy >/dev/null; then
    say "Caddy (Webserver mit automatischem HTTPS) installieren"
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y -qq curl ca-certificates debian-keyring debian-archive-keyring apt-transport-https gnupg >/dev/null
    curl -fsSL 'https://dl.cloudsmith.io/public/caddy/stable/gpg.key' | gpg --dearmor --yes -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
    curl -fsSL 'https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt' > /etc/apt/sources.list.d/caddy-stable.list
    apt-get update -qq
    apt-get install -y -qq caddy >/dev/null
  fi

  say "HTTPS für $DOMAIN einrichten"
  mkdir -p "${SITE%/*}"
  touch "$CADDYFILE"
  WORK="$(mktemp -d)"
  trap 'rm -rf "$WORK"' EXIT
  CADDY_OLD="$WORK/alt"; CADDY_NEW="$WORK/neu"; SITE_OLD="$WORK/seite"
  cp "$CADDYFILE" "$CADDY_OLD"
  if [ -f "$SITE" ]; then cp -p "$SITE" "$SITE_OLD"; fi
  restore_caddy() {
    cat "$CADDY_OLD" > "$CADDYFILE"
    if [ -f "$SITE_OLD" ]; then cp -p "$SITE_OLD" "$SITE"; else rm -f "$SITE"; fi
  }
  # Standard-Seite von Caddy (Port 80) komplett auskommentieren. Eigene Seiten auf
  # Port 80 bleiben unverändert. Repariert auch Dateien, in denen eine ältere
  # Version dieses Skripts nur die erste Zeile auskommentiert hat.
  awk '
    function flush_block(off,   i) {
      for (i = 1; i <= n; i++) print ((off && lines[i] !~ /^#/) ? "# " lines[i] : lines[i])
      n = 0; inside = 0
    }
    !inside && /^(# )?:80[ \t]*\{[ \t\r]*$/ { inside = 1; own = 0; n = 1; lines[1] = $0; next }
    inside {
      lines[++n] = $0
      if ($0 ~ /^#[ \t]*\}/) { flush_block(0); next }
      if ($0 ~ /^\}[ \t\r]*$/) { flush_block(!own); next }
      if ($0 !~ /^[ \t\r]*(#.*)?$/ && $0 !~ /^[ \t]*root[ \t]+(\*[ \t]+)?\/usr\/share\/caddy[ \t\r]*$/ && $0 !~ /^[ \t]*file_server[ \t\r]*$/) own = 1
      next
    }
    { print }
    END { if (inside) flush_block(0) }
  ' "$CADDY_OLD" > "$CADDY_NEW"
  grep -q '^[[:space:]]*import /etc/caddy/sites/\*' "$CADDY_NEW" || printf '\nimport /etc/caddy/sites/*\n' >> "$CADDY_NEW"
  # Kennwort zwischen Caddy und NexoraVault: Nur mit ihm gilt die von Caddy gemeldete IP-Adresse
  # der Besucher. Sonst könnte sich jedes Programm auf diesem Server als beliebige Adresse ausgeben.
  SECRET="$(sed -n 's/^NV_PROXY_SECRET=//p' "$ENV_FILE" | tail -n 1)"
  [[ "$SECRET" =~ ^[0-9a-f]{64}$ ]] || SECRET="$(od -An -tx1 -N32 /dev/urandom | tr -d ' \n')"
  [ "${#SECRET}" -eq 64 ] || die "Kennwort für Caddy konnte nicht erzeugt werden"
  touch "$SITE"
  chown root:caddy "$SITE"
  chmod 0640 "$SITE"
  cat > "$SITE" <<EOF
$DOMAIN {
	encode zstd gzip
	request_body {
		max_size 1GB
	}
	reverse_proxy $UPSTREAM {
		header_up X-Real-IP {remote_host}
		header_up X-NV-Proxy $SECRET
	}
}
EOF
  cat "$CADDY_NEW" > "$CADDYFILE"
  if ! CADDY_ERR="$(caddy validate --adapter caddyfile --config "$CADDYFILE" 2>&1)"; then
    restore_caddy
    printf '%s\n' "$CADDY_ERR" | tail -n 3 >&2
    die "Caddy-Konfiguration ungültig – es wurde nichts verändert, bitte $CADDYFILE prüfen"
  fi
  systemctl enable caddy >/dev/null 2>&1 || true
  if ! systemctl reload-or-restart caddy; then
    # Zurück zur vorigen Einstellung, damit andere Seiten (und die alte Domain) erreichbar bleiben
    restore_caddy
    systemctl reload-or-restart caddy || true
    die "Caddy nimmt die neue Einstellung nicht an – die vorige gilt wieder. Siehe: journalctl -u caddy -n 50"
  fi
fi

# Adresse in NexoraVault eintragen (Links in E-Mails und Verträgen, sichere Cookies, App)
URL="https://$DOMAIN"
set_env() { # Name Wert – leerer Wert entfernt die Zeile
  if [ -z "$2" ]; then
    sed -i "/^$1=/d" "$ENV_FILE"
  elif grep -q "^$1=" "$ENV_FILE"; then
    sed -i "s|^$1=.*|$1=$2|" "$ENV_FILE"
  else
    printf '\n%s=%s\n' "$1" "$2" >> "$ENV_FILE"
  fi
}
ENV_OLD="$(cat "$ENV_FILE")"
set_env NV_PUBLIC_URL "$URL"
# Ein eigener Reverse-Proxy kennt das Kennwort nicht – dann darf es nicht verlangt werden
set_env NV_PROXY_SECRET "${SECRET:-}"
chown root:nexoravault "$ENV_FILE"
chmod 0640 "$ENV_FILE"
if [ "$(cat "$ENV_FILE")" != "$ENV_OLD" ]; then
  systemctl restart nexoravault || true
  sleep 2
  if ! systemctl is-active --quiet nexoravault; then
    printf '%s\n' "$ENV_OLD" > "$ENV_FILE"
    systemctl restart nexoravault || true
    die "Dienst startet mit der neuen Adresse nicht – die vorige gilt wieder. Siehe: journalctl -u nexoravault -n 50"
  fi
fi

if [ "$CADDY" -eq 1 ]; then
  say "Auf das HTTPS-Zertifikat warten (höchstens 60 Sekunden)"
  OK=0
  for _ in $(seq 1 20); do
    if curl -fsS -m 5 --noproxy '*' --resolve "$DOMAIN:443:127.0.0.1" "$URL/healthz" >/dev/null 2>&1; then OK=1; break; fi
    sleep 3
  done
  if [ "$OK" -eq 1 ]; then
    say "Fertig: $URL"
  else
    warn "Eingerichtet, aber $URL antwortet noch nicht mit gültigem Zertifikat."
    echo "  Prüfe: Zeigt die Domain auf diesen Server? Sind Port 80 und 443 in der Firewall offen?"
    echo "  Caddy versucht es von selbst weiter. Protokoll: journalctl -u caddy -n 50"
  fi
else
  say "Adresse eingetragen: $URL"
  echo "  Dein Reverse-Proxy muss auf $UPSTREAM weiterleiten und die Adresse der Besucher selbst setzen, bei nginx:"
  echo "    proxy_set_header X-Forwarded-For \$remote_addr;"
  echo "    proxy_set_header X-Real-IP \$remote_addr;"
fi
case "$LISTEN" in
  127.*|localhost:*|\[::1\]:*) ;;
  *) warn "NexoraVault ist zusätzlich direkt über $LISTEN erreichbar. Die Anmeldung klappt ab jetzt nur noch über $URL. Port ${LISTEN##*:} sollte von außen gesperrt sein." ;;
esac
DOMAIN_SH
chmod 0755 /usr/local/sbin/nexoravault-domain

systemctl daemon-reload
systemctl enable --now nexoravault-update.path >/dev/null 2>&1 || true
systemctl enable nexoravault >/dev/null 2>&1
# Ab 0.4.1 startet NexoraVault nur dann mit einer unverschlüsselten Datenbank, wenn das so gewollt ist
# (Schutz vor untergeschobenen Datenbanken). Wer die Verschlüsselung früher abgeschaltet hat, bekommt
# das hier genau einmal vermerkt. NOTED liegt absichtlich nicht im Datenordner: Eine später
# zurückgespielte, veränderte Sicherung wird so nicht von selbst als gewollt eingetragen.
NOTED=/etc/nexoravault/speicherart-vermerkt
# Eine unterbrochene Umstellung (Datei „converting“) führt nur der Mensch selbst zu Ende.
if [ ! -e "$NOTED" ] && [ ! -e /var/lib/nexoravault/converting ]; then
  if ! grep -q '^NV_ENCRYPTION=false' "$ENV_FILE" \
    && [ "$(head -c 15 /var/lib/nexoravault/nexoravault.db 2>/dev/null | tr -d '\0')" = "SQLite format 3" ]; then
    systemctl stop nexoravault || true
    # Klappt es nicht, trotzdem weiter: Der Dienst wird gleich wieder gestartet, nächstes Update neuer Versuch
    if runuser -u nexoravault -- /usr/local/bin/nexoravault encryption off; then
      touch "$NOTED"
    else
      say "Hinweis: Die unverschlüsselte Speicherung konnte nicht vermerkt werden (Grund siehe oben)."
    fi
  else
    touch "$NOTED"
  fi
fi
systemctl restart nexoravault
sleep 2
systemctl is-active --quiet nexoravault || die "Dienst startet nicht – siehe: journalctl -u nexoravault -n 50"

if [ -n "$DOMAIN" ]; then
  # Scheitert nur die Domain, ist NexoraVault trotzdem installiert – später nachholen.
  DOMAIN_ARGS=("$DOMAIN")
  if [ "$CADDY" -eq 0 ]; then DOMAIN_ARGS+=(--no-caddy); fi
  /usr/local/sbin/nexoravault-domain "${DOMAIN_ARGS[@]}" || DOMAIN_FAILED=1
elif [ "$UPDATE" -eq 1 ] && [ "$CADDY" -eq 1 ]; then
  # Früher eingerichtete Domain: das Kennwort zwischen Caddy und NexoraVault nachtragen. Nur wenn die
  # Seite noch genau so ist, wie dieses Skript sie angelegt hat, und Caddy sie auch benutzt.
  SITE=/etc/caddy/sites/nexoravault.caddy
  SITE_DOMAIN="$(sed -n '1s/^\([A-Za-z0-9.-]*\) {$/\1/p' "$SITE" 2>/dev/null || true)"
  if [ -n "$SITE_DOMAIN" ] && ! grep -q '^NV_PROXY_SECRET=' "$ENV_FILE" \
    && grep -qxF "NV_PUBLIC_URL=https://$SITE_DOMAIN" "$ENV_FILE" \
    && grep -q '^[[:space:]]*import /etc/caddy/sites/\*' /etc/caddy/Caddyfile 2>/dev/null \
    && systemctl is-active --quiet caddy \
    && printf '%s {\n\tencode zstd gzip\n\trequest_body {\n\t\tmax_size 1GB\n\t}\n\treverse_proxy 127.0.0.1:%s {\n\t\theader_up X-Real-IP {remote_host}\n\t}\n}\n' "$SITE_DOMAIN" "$PORT" | cmp -s - "$SITE"; then
    /usr/local/sbin/nexoravault-domain "$SITE_DOMAIN" \
      || say "Hinweis: Das Kennwort zwischen Caddy und NexoraVault wurde nicht eingetragen (Grund siehe oben). NexoraVault läuft wie bisher weiter."
  fi
fi

# ---------------------------------------------------------------- Alte Scanner-Freigabe entfernen
# Den Scanner-Ordner gibt es seit 0.2.6 nicht mehr. Eine früher eingerichtete
# Netzwerkfreigabe (Samba) wird beim Update entfernt, damit kein Ordner offen bleibt.
SHARE_CONF=/etc/samba/nexoravault-scanner.conf
if [ -f "$SHARE_CONF" ] || [ -f /etc/nexoravault/scanner-share.txt ]; then
  say "Alte Netzwerkfreigabe des Scanner-Ordners entfernen"
  if [ -f /etc/samba/smb.conf ]; then
    sed -i "\#^include = $SHARE_CONF\$#d" /etc/samba/smb.conf
  fi
  rm -f "$SHARE_CONF" /etc/nexoravault/scanner-share.txt
  if command -v smbpasswd >/dev/null 2>&1; then smbpasswd -x nvscan >/dev/null 2>&1 || true; fi
  if id nvscan >/dev/null 2>&1; then userdel nvscan >/dev/null 2>&1 || true; fi
  systemctl reload smbd >/dev/null 2>&1 || true
  SHARE_REMOVED=1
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
if [ "${DOMAIN_FAILED:-0}" = "1" ]; then
  echo
  echo "  ACHTUNG: Die Domain $DOMAIN konnte nicht eingerichtet werden (Fehler siehe oben)."
  echo "  NexoraVault selbst läuft. Danach nachholen: sudo nexoravault-domain $DOMAIN"
elif [ "$UPDATE" -eq 0 ] && [ -z "$DOMAIN" ]; then
  echo
  echo "  NexoraVault ist bisher nur auf diesem Server selbst erreichbar."
  echo "  Domain hinzufügen: sudo nexoravault-domain vault.example.com"
fi
if [ "${SHARE_REMOVED:-0}" = "1" ]; then
  echo
  echo "  Hinweis: Die Netzwerkfreigabe des Scanner-Ordners wurde entfernt (Funktion gibt es nicht mehr)."
  echo "  Samba selbst ist noch installiert – nicht mehr gebraucht? apt remove samba"
  echo "  Port 445 in der Firewall kann wieder geschlossen werden."
fi
