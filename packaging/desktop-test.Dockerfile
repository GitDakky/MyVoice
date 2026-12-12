FROM myvoice-test:trixie
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends libxkbcommon-x11-0 pulseaudio pulseaudio-utils libasound2-plugins xclip imagemagick && rm -rf /var/lib/apt/lists/*
ENV HOME=/home/test LIBGL_ALWAYS_SOFTWARE=1
RUN useradd -m test
USER test
