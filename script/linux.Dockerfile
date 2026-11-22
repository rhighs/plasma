FROM rust:1.93.1-bookworm
RUN apt-get update \
 && apt-get install -y --no-install-recommends git pkg-config libssl-dev ca-certificates procps python3 \
 && rm -rf /var/lib/apt/lists/* \
 && rustup component add rustfmt clippy \
 && useradd -m -u 1000 plasma \
 && mkdir -p /target /usr/local/cargo/registry \
 && chown -R plasma /target /usr/local/cargo \
 && git config --system --add safe.directory '*'
USER plasma
