FROM rust:latest-slim AS builder
FROM rust:latest@sha256:0000000000000000000000000000000000000000000000000000000000000001 AS pinned
FROM rust:latest
RUN cargo build --release
