# Static musl server on an empty image. Multi-arch without emulation: the build stage runs on the
# builder's own platform and cross-compiles. The server has no C dependencies, so rust-lld links it.
FROM --platform=$BUILDPLATFORM rust:alpine AS build
ARG TARGETARCH
RUN case "$TARGETARCH" in \
      amd64) echo x86_64-unknown-linux-musl ;; \
      arm64) echo aarch64-unknown-linux-musl ;; \
      *) echo "unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac > /rust-target \
 && rustup target add "$(cat /rust-target)"
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
WORKDIR /src
COPY . .
RUN target="$(cat /rust-target)" \
 && cargo build --release --locked -p envpaste-server --target "$target" \
 && cp "target/$target/release/envpaste-server" /envpaste-server

FROM scratch
COPY --from=build /envpaste-server /envpaste-server
USER 65534:65534
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s CMD ["/envpaste-server", "--healthcheck"]
ENTRYPOINT ["/envpaste-server"]
