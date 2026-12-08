# Multi-stage optica web server
FROM rust:1.89.0-trixie AS builder
WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential cmake pkg-config nasm libheif-dev libdav1d-dev \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY core ./core
COPY cli ./cli
COPY server ./server
COPY benchmark ./benchmark
COPY optica.toml ./optica.toml

RUN cargo build --locked --release -p optica-server -p optica-cli

FROM debian:trixie-slim AS runtime
# Debian's libheif1 package pulls in the HEIC decoder dependency; libdav1d7 covers AVIF decode.
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates libheif1 libdav1d7 \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/target/release/optica-server /usr/local/bin/optica-server
COPY --from=builder /app/target/release/optica /usr/local/bin/optica
COPY optica.toml /app/optica.toml

ENV HOST=0.0.0.0
ENV PORT=8080
EXPOSE 8080

CMD ["optica-server"]
