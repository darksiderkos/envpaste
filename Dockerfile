# envpaste-server: static musl binary in an empty image.
FROM rust:alpine AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p envpaste-server

FROM scratch
COPY --from=build /src/target/release/envpaste-server /envpaste-server
USER 65534:65534
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s CMD ["/envpaste-server", "--healthcheck"]
ENTRYPOINT ["/envpaste-server"]
