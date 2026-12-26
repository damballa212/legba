FROM rust:1-bookworm AS build
WORKDIR /build
COPY scripts/install-bindgen.sh scripts/build-web.sh ./scripts/
RUN rustup target add wasm32-unknown-unknown && \
    if [ "$(uname -m)" = x86_64 ]; then ./scripts/install-bindgen.sh /usr/local/bin; \
    else cargo install wasm-bindgen-cli --version =0.2.131 --locked; fi
COPY web ./web
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target,sharing=locked \
    CARGO_BUILD_JOBS=2 ./scripts/build-web.sh
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
ENV SQLX_OFFLINE=true CARGO_BUILD_JOBS=2 CARGO_PROFILE_RELEASE_DEBUG=0
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target,sharing=locked \
    cargo build --release --locked --features panel --bin legba && cp target/release/legba /usr/local/bin/legba

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl ffmpeg \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/legba /usr/local/bin/legba
RUN install -d -m 700 -o 65532 -g 65532 /var/lib/quip
ENV QUIP_STATE_DIR=/var/lib/quip
USER 65532:65532
ENTRYPOINT ["legba"]
