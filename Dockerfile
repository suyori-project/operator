FROM docker.io/library/rust:1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS builder
WORKDIR /src
COPY . .
ARG CARGO_BUILD_JOBS=4
RUN cargo build --release --locked --bin suyori-operator

FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
COPY --from=builder /src/target/release/suyori-operator /usr/local/bin/suyori-operator
USER 65532:65532
EXPOSE 8081
ENTRYPOINT ["/usr/local/bin/suyori-operator"]
CMD ["run"]
