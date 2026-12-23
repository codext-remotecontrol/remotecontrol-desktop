# syntax=docker/dockerfile:1
# Demo computer for app review. Build from the repository root:
#   docker build -f deploy/demo-host/Dockerfile -t rc-demo-host .
FROM rust:1-slim-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake g++ make pkg-config && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# The workspace lists the desktop app; its manifest with empty sources is enough to build rc-cli.
COPY apps/desktop/src-tauri/Cargo.toml ./apps/desktop/src-tauri/Cargo.toml
RUN mkdir -p apps/desktop/src-tauri/src && touch apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/main.rs
# Two jobs: the server this is built on runs other things.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=rc-demo-target,sharing=locked \
    nice cargo build --release --locked -j 2 -p rc-cli && cp target/release/rc-cli /rc-cli

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates curl locales nftables procps tzdata \
      dbus-daemon gvfs wmctrl xvfb \
      xfce4-panel xfce4-settings xfce4-docklike-plugin xfce4-whiskermenu-plugin xfdesktop4 xfwm4 \
      bibata-cursor-theme fonts-inter fonts-jetbrains-mono fonts-noto-color-emoji orchis-gtk-theme papirus-icon-theme \
      drawing gnome-calculator libreoffice-calc libreoffice-gtk3 libreoffice-writer librsvg2-bin librsvg2-common mousepad ristretto \
      thunar tumbler xfce4-terminal \
 && rm -rf /var/lib/apt/lists/* /usr/share/doc /usr/share/man \
      /usr/share/icons/Bibata-Original-* /usr/share/icons/Bibata-Modern-Amber /usr/share/icons/Bibata-Modern-Classic \
 && echo "en_US.UTF-8 UTF-8" > /etc/locale.gen && locale-gen \
 && dbus-uuidgen > /etc/machine-id \
 && useradd --uid 61000 --user-group --home-dir /home/demo --shell /bin/bash --comment Demo demo \
 && useradd --uid 61001 --user-group --home-dir /nonexistent --shell /usr/sbin/nologin x \
 && useradd --uid 61002 --user-group --groups demo --home-dir /home/demo --shell /usr/sbin/nologin rc \
 && mkdir -p /data /home/demo /usr/share/backgrounds

COPY --from=build /rc-cli /usr/local/bin/rc-cli
COPY deploy/demo-host/entrypoint.sh /usr/local/sbin/demo-entrypoint
COPY deploy/demo-host/desktop.sh /usr/local/bin/demo-desktop
COPY deploy/demo-host/firewall.nft /etc/demo/firewall.nft
COPY deploy/demo-host/home /usr/share/demo-home
COPY deploy/demo-host/art deploy/demo-host/office /tmp/build/

# The pictures and documents; only the demo's apps in the menu; title bar buttons in the size of the title bar and
# without stray dark pixels; no setuid programs.
RUN cd /tmp/build \
 && rsvg-convert wallpaper.svg -o /usr/share/backgrounds/demo.png \
 && mv apps.svg /usr/share/icons/hicolor/scalable/apps/demo-apps.svg && rm wallpaper.svg \
 && for f in *.svg; do rsvg-convert "$f" -o "/usr/share/demo-home/Pictures/${f%.svg}.png"; done \
 && HOME=/tmp/build soffice --headless --convert-to ods --outdir /usr/share/demo-home/Documents *.fods \
 && HOME=/tmp/build soffice --headless --convert-to odt --outdir /usr/share/demo-home/Documents *.fodt \
 && cd / && rm -rf /tmp/build && find /usr/share/demo-home -name .gitkeep -delete \
 && ln -s ../Documents/Welcome.txt /usr/share/demo-home/Desktop/Welcome.txt \
 && cd /usr/share/applications && for f in *.desktop; do case $f in \
      thunar.desktop|org.xfce.mousepad.desktop|libreoffice-calc.desktop|libreoffice-writer.desktop|xfce4-terminal.desktop) ;; \
      com.github.maoschanz.drawing.desktop|org.gnome.Calculator.desktop|org.xfce.ristretto.desktop) ;; \
      *) sed -i '/^NoDisplay=/d; s/^\[Desktop Entry\]$/&\nNoDisplay=true/' "$f" ;; esac; done \
 && cd /usr/share/themes/Orchis-Light-hdpi/xfwm4 && sed -i 's/width="34" height="36"/width="51" height="51" viewBox="0 1 34 34"/' *.svg \
 && sed -i 's/^\(". c\) #3[0-9A-F]*"/\1 None"/' *-inactive.xpm \
 && gtk-update-icon-cache -f /usr/share/icons/hicolor \
 && find / -xdev -type f -perm /6000 -exec chmod a-s {} +

HEALTHCHECK --interval=60s --timeout=5s --start-period=120s --retries=3 \
  CMD test $(($(date +%s) - $(stat -c %Y /run/state/online))) -lt 200
ENTRYPOINT ["/usr/local/sbin/demo-entrypoint"]
