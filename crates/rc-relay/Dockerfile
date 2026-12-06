# syntax=docker/dockerfile:1
# Build from the repository root:
#   docker build -f crates/rc-relay/Dockerfile -t rc-relay .
FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# The workspace lists the desktop app; its manifest with empty sources is enough to build the relay.
COPY apps/desktop/src-tauri/Cargo.toml ./apps/desktop/src-tauri/Cargo.toml
RUN mkdir -p apps/desktop/src-tauri/src && touch apps/desktop/src-tauri/src/lib.rs apps/desktop/src-tauri/src/main.rs
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo build --release --locked -p rc-relay \
 && cp target/release/rc-relay /rc-relay \
 && mkdir /data

FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /rc-relay /usr/local/bin/rc-relay
COPY --from=build --chown=nonroot:nonroot /data /data
ENV RC_RELAY_BIND=0.0.0.0:8080 RC_RELAY_DATA=/data
EXPOSE 8080
VOLUME /data
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s CMD ["/usr/local/bin/rc-relay", "--healthcheck"]
ENTRYPOINT ["/usr/local/bin/rc-relay"]
