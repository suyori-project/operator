FROM rust:1-slim-bookworm AS builder
WORKDIR /src
COPY . .
RUN cargo build --release --locked --bin suyori-operator

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=builder /src/target/release/suyori-operator /usr/local/bin/suyori-operator
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/suyori-operator"]
CMD ["run"]
