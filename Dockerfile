# The image: the program and the certificates of public authorities, nothing else. The program is built before, for
# each processor, into dist/linux-amd64/ryvista and dist/linux-arm64/ryvista (see .github/workflows/release.yml).
ARG CERTS=alpine:3.24
FROM ${CERTS} AS certs

FROM scratch
ARG TARGETARCH
COPY --from=certs /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY LICENSE NOTICE THIRD-PARTY.md /licenses/
COPY dist/linux-${TARGETARCH}/ryvista /ryvista
USER 65532:65532
EXPOSE 5602
ENTRYPOINT ["/ryvista", "--no-browser", "--listen", "0.0.0.0:5602"]
