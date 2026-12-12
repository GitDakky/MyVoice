FROM debian:trixie-slim
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends libasound2t64 libxkbcommon0 libx11-6 libxcb1 libxrandr2 libxi6 libxcursor1 libxinerama1 libgl1-mesa-dri libgl1 libegl1 libwayland-client0 xvfb xauth xdotool wine64 wine fonts-dejavu-core && rm -rf /var/lib/apt/lists/*
ENV WINEDEBUG=-all WINEPREFIX=/root/myvoice-wine
WORKDIR /app
