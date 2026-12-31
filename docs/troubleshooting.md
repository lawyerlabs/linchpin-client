# Troubleshooting

Last updated 2026-12-31. This page is for Linchpin 0.1.1, which is not released.
The steps come from the code. Most are not yet tried on a packaged install.

Run server commands in the Linchpin folder.

**Warning:** Do not delete the folder `data/`. It has all Linchpin data and
credentials.

## Record

| What you see | What to do |
|---|---|
| Setup says it could not get the speech model | Check the free disk space and that the computer can reach `huggingface.co` and `*.hf.co`. Set `HTTPS_PROXY` in `.env` if you use a proxy. Run `docker compose run --rm init`, then `docker compose restart app`. Setup continues a partial download. |
| **Admin > Recording** says Linchpin cannot use the speech model | Run `docker compose run --rm init`. When it ends, select **Try again**. |
| **Admin > Recording** says Linchpin cannot open the recording folder | Check that the drive is connected and that Linchpin can write to it. If the recording key is missing, restore it from a backup. Then select **Try again**. |
| "Recordings are not available yet." | Record is not set up, or it is unavailable and you have no recordings. An administrator checks **Admin > Recording**. |
| A recording stays on "Transcribing" | It can wait for the speech model. An administrator checks **Admin > Recording**. |
| "Transcription failed" or "Part of the transcript is missing" | Select **Try again**. The audio is kept until it has a full transcript or you delete it. |
| "Recording needs a secure connection." | Open Linchpin at its address that starts with `https://`. |
| "No microphone was found." or "Microphone access was denied." | Connect a microphone, or allow access in the browser. Then try again. |
| "Your storage for recordings is full." | Delete recordings that you do not need. |
| "Interrupted. Not all of it may be saved." | Select **Save what was recorded**. |

Without internet access, put `config.json`, `tokenizer.json` and
`model.safetensors` of `openai/whisper-tiny`, revision
`169d4a4341b33bc18d8881c4b69c2e104e1cc0af`, in
`data/app-config/models/whisper-tiny/` as your own user. Then run
`docker compose run --rm init` and `docker compose restart app`.

## Sign

| What you see | What to do |
|---|---|
| "Sign is not available yet." | A new installation cannot activate Sign in this build. A firm that was connected before 0.1.1: contact Linchpin. |
| Email is shown as not ready | Set up or test email on **Admin > Email**. |
| "Your firm has used its monthly Sign allowance." | Send after the renewal date. Then save a fresh revision, review it and send. |
| Send outcome is unknown | **Do not send again.** Use **Check status**. |
| "Nothing was sent. Sign is not ready." | Contact Linchpin. |
| Everyone has signed, but the app could not file the documents | The app keeps trying. Do not send again. If this stays for more than one hour, tell your administrator. |
| The signing service erased the documents and the server does not have all of them | Do not delete anything. Tell your administrator and give the request title. Look in the completion emails and your backups. |
| The filed documents do not match the signing service | Keep the filed copy. Do not send again. Tell your administrator. |
| A completed copy was not confirmed as sent | Ask each person listed. Download the signed PDF from **Filed records** and send it to a person who did not get it. |
| The sender's email says that files did not fit | The copy is incomplete. Linchpin does not mark it. Download the files from **Filed records** and give them to the sender. |
| A signer's email says the signed document is available from the owner | The copy is incomplete. Linchpin does not mark it. Download the signed PDF from **Filed records** and send it to the signer. |
| Adobe Reader shows a warning about the seal | This can happen. The seal uses Linchpin's own self-signed certificate. See [the seal on signed PDFs](features/document-signing.md#the-seal-on-signed-pdfs). |

## Backup and restore

| Message | What to do |
|---|---|
| "Linchpin is running. Stop it first" | Stop Linchpin, then run the command again. |
| "capture.data_dir is not /instance/app-state/capture" | The backup would miss the recordings. Restore the default folder in `data/app-config/app.json`, or ask your operator. |
| "capture.key is missing" or "draft.key is missing" | Do not make a new key. Find the key in an earlier backup, or ask your operator. |
| "this installation already has data" | Restore into a new folder with no data. A restore never replaces data. |
| "not enough free disk space to restore" | Free the space that the message asks for. Nothing was changed. |
| "This backup is from before backups included Capture" | It has no recordings. After the restore, run `docker compose run --rm init` before you start Linchpin. |
| The restore did not finish | Run the same command again. Do not run setup or start Linchpin first. |

For a signed release, follow
[Restore on a new computer](../deploy/compose/LINUX-BUNDLE.md#restore-on-a-new-computer).
