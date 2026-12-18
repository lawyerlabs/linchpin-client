FROM scratch
COPY role /role
ARG FIXTURE_ROLE
LABEL dev.linchpin.synthetic-role=$FIXTURE_ROLE
USER 65532:65532
ENTRYPOINT ["/role"]
