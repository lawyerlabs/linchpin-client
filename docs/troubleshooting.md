# Troubleshooting

Last updated 2026-12-31. This page is for Linchpin 0.1.1, which is not released.
The steps come from the code and automated tests. Most are not yet tried on a
packaged install.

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
| "This browser cannot record." | Use a current Chrome or Edge. |
| "Linchpin cannot save right now and keeps trying." | Keep the tab open. If it says that you are signed out, sign in again in another tab. |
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
| "Free Sign registration is not available yet." | Registration is not open yet. |
| "Sign is not ready. Ask your administrator." | An administrator opens **Admin > Signing** and finishes the step it shows. |
| "Sign is not available yet. It is not set up on this server." | Set up the Share device, then run setup again. |
| No code arrives | Check the address and the junk folder. Select **Send a new code**, or **Change email**. |
| The code is refused or has expired | Select **Send a new code** and type the newest code. |
| "Too many requests. Wait and try again." | Wait, then try again. |
| "That address already has a Sign account." | Use a different address. |
| "Free Sign for this address is in use on another computer." | Select **Move to this computer** if the page offers it. If not, contact Linchpin. |
| "This PDF has interactive form fields." | Use a copy that shows the completed values on the page and has no fields. |
| "This PDF is over 10 MiB" | Use a smaller file. |
| "Sign could not accept this request." | Nothing was sent. The PDF may be damaged or too large to check. Save the PDF again in another program, or split a very long PDF. |
| "Sign is busy." | Nothing was sent. Review the request and send it again in a few minutes. |
| Email is shown as not ready | Set up or test email on **Admin > Email**. |
| "Your firm has used its monthly Sign allowance." or "Your firm used its 10 signature requests this month." | Send after the renewal date. Then save a fresh revision, review it and send. |
| Send outcome is unknown | **Do not send again.** Use **Check status**. |
| "Nothing was sent. Sign is not ready." | Contact Linchpin. |
| Everyone has signed, but the app could not file the documents | The app keeps trying. Do not send again. If this stays for more than one hour, tell your administrator. |
| The signing service erased the documents and the server does not have all of them | Do not delete anything. Tell your administrator and give the request title. Look in the completion emails and your backups. |
| The filed documents do not match the signing service | Keep the filed copy. Do not send again. Tell your administrator. |
| A completed copy was not confirmed as sent | Ask each person listed. Download the signed PDF from **Filed records** and send it to a person who did not get it. |
| The sender's email says that files did not fit | The copy is incomplete. Linchpin does not mark it. Download the files from **Filed records** and give them to the sender. |
| A signer's email says the signed document is available from the owner | The copy is incomplete. Linchpin does not mark it. Download the signed PDF from **Filed records** and send it to the signer. |
| A PDF viewer shows a warning about the seal | This can happen. The seal uses Linchpin's own self-signed certificate. See [the seal on signed PDFs](features/document-signing.md#the-seal-on-signed-pdfs). |

## Backup and restore

| Message | What to do |
|---|---|
| "Linchpin is running. Stop it first" | Stop Linchpin, then run the command again. |
| "Linchpin recovery or offline backup is running." | Wait for the backup or restore to finish. |
| "A restore or a move of data did not finish." | Run that command again. |
| "Linchpin could not verify that recovery is complete." | Run `docker compose logs guard-init` and give the result to your operator. |
| Sign cannot send after a restore | Sign mail is paused. Do not change the mail settings. Follow [Sign mail after a restore](../deploy/compose/DESKTOP.md#sign-mail-after-a-restore). |
| "sign.state_dir is not /instance/app-state" | The backup would miss Sign data. Restore the default folder in `data/app-config/app.json`, or ask your operator. |
| "capture.data_dir is not /instance/app-state/capture" | The backup would miss the recordings. Restore the default folder in `data/app-config/app.json`, or ask your operator. |
| "capture.key is missing" or "draft.key is missing" | Do not make a new key. Find the key in an earlier backup, or ask your operator. |
| "this installation already has data" | Restore into a new folder with no data. A restore never replaces data. |
| "not enough free disk space to restore" | Free the space that the message asks for. Nothing was changed. |
| "This backup predates Sign recovery." | It can miss Sign drafts, requests and registration. Check them after the restore. |
| "This backup is from before backups included Capture" | It has no recordings. After the restore, run `docker compose run --rm init` before you start Linchpin. |
| The restore did not finish | Run the same command again. Do not run setup or start Linchpin first. |

For a signed release, follow
[Restore on a new computer](../deploy/compose/LINUX-BUNDLE.md#restore-on-a-new-computer).
