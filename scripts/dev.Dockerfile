# Toolchain for contributors without a local Rust install. Used by scripts/cargo.sh.
FROM rust:alpine
RUN rustup component add clippy rustfmt
