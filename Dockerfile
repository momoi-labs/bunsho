FROM rust:1.99-slim-bookworm AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY src/ src/
COPY migrations/ migrations/
COPY assets/ assets/
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 65532 bunsho \
    && useradd --key UID_MAX=65532 --uid 65532 --gid 65532 \
        --no-create-home --shell /usr/sbin/nologin bunsho
COPY --from=builder /build/target/release/bunsho /usr/local/bin/bunsho
USER 65532:65532
ENV BUNSHO_LISTEN=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/bunsho"]
CMD ["serve"]
