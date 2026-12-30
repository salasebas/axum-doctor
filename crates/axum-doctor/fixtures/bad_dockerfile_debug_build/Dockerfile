FROM rust:1.90 AS test
RUN cargo build

FROM rust:1.90
# cargo build in a comment
RUN cargo build -r
RUN cargo build --profile release
RUN cargo build --release
RUN cargo build --profile dist
RUN cargo build \
    # cargo build in a continuation
    --release
RUN cargo build --profile dev
RUN cargo build --release && cargo build
RUN cargo build && cargo build --release
RUN cargo build -r && \
    cargo build --profile=dev
RUN cargo build --profile=release && cargo build --profile=dist
RUN echo "cargo build" && cargo build -r
RUN cargo build -qr
RUN cargo build -pbad-dockerfile-debug-build
RUN /usr/local/cargo/bin/cargo build
RUN /usr/local/cargo/bin/cargo build -r
RUN cargo build 2>&1 --release
RUN cargo build --release>/dev/null 2>&1
RUN cargo build 2>&1 && cargo build --release
