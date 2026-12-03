FROM docker.io/library/alpine@sha256:469c9ea410b9215eaee7976ba6c0639039b444be8e5d638f7abbada189971eb2
RUN apk add --no-cache \
        git=2.52.1-r0 ripgrep=15.1.0-r0 python3=3.12.16-r0 \
        brotli-libs=1.2.1-r0 c-ares=1.34.9-r0 libunistring=1.4.1-r0 \
        libidn2=2.3.8-r0 nghttp2-libs=1.69.0-r0 libpsl=0.21.5-r3 \
        zstd-libs=1.6.0-r1 libcurl=8.23.0-r0 libexpat=2.11.0-r0 pcre2=10.49-r0 \
        git-init-template=2.52.1-r0 libbz2=1.0.8-r6 libffi=3.8.2-r0 gdbm=1.26-r0 \
        xz-libs=5.8.4-r0 libgcc=15.2.0-r2 libstdc++=15.2.0-r2 mpdecimal=4.0.1-r0 \
        ncurses-terminfo-base=6.5_p20251123-r0 libncursesw=6.5_p20251123-r0 \
        libpanelw=6.5_p20251123-r0 readline=8.3.1-r0 sqlite-libs=3.53.4-r0 \
        python3-pycache-pyc0=3.12.16-r0 python3-pyc=3.12.16-r0 pyc=3.12.16-r0 \
    && rm -f /var/log/apk.log \
    && addgroup -g 1000 plasma && adduser -D -u 1000 -G plasma plasma \
    && mkdir /workspace && chown 1000:1000 /workspace && chmod 0700 /workspace
LABEL dev.plasma.sandbox.recipe=alpine-3.23-v1
ENV HOME=/home/plasma
WORKDIR /workspace
USER 1000:1000
