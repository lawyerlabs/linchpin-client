# Guided setup turns Record on and downloads the speech model

- `deploy/compose/desktop-setup.py` downloads `openai/whisper-tiny` at a fixed revision into
  `data/app-config/models/whisper-tiny`, checks size and SHA-256, continues partial downloads, and
  never fails setup. It sets `capture` when `app.json` has none, and keeps any other choice.
- `compose.desktop.yaml` passes the proxy variables and `LINCHPIN_MODEL_DOWNLOAD` to `init`. The
  container rehearsals set `LINCHPIN_MODEL_DOWNLOAD=off`.
- Model repair and older installations use `docker compose run --rm init`. `setup.sh --signed`
  cannot be used on an installed release, because `linchpin-stack prepare` refuses it.
- The install guide describes behaviour of backup and the app that lands in separate changes:
  recordings in the backup, and an app that starts without the model. Release them together.
