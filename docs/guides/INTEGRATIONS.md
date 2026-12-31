# Connect local providers and tools

[Reliquary AI](../../README.md) · [CLI setup](CLI.md)

These optional integrations are separate from archiving. A local provider can log or forward a request. Check the service, endpoint and permissions before sharing questions or inventory. Keep model files and responses untrusted.

- [Try Qwen in the Mac app](#try-qwen-in-the-mac-app)
- [Compare a provider weight without importing it](#compare-a-provider-weight-without-importing-it)
- [Ask a running app for its model list](#ask-a-running-app-for-its-model-list)
- [Check what LM Studio reports as loaded](#check-what-lm-studio-reports-as-loaded)
- [Import into local Ollama](#import-into-local-ollama)
- [Load or unload an Ollama import](#load-or-unload-an-ollama-import)
- [Chat with an already loaded Ollama import](#chat-with-an-already-loaded-ollama-import)
- [Ask a local provider](#ask-a-local-provider)
  - [Ask a verified Ollama import from the terminal](#ask-a-verified-ollama-import-from-the-terminal)
  - [Ask LM Studio from the terminal](#ask-lm-studio-from-the-terminal)
  - [Ask by provider model name](#ask-from-the-terminal)
- [Local MCP inspection and offline jobs](#local-mcp-inspection-and-offline-jobs)
- [Optional MCP inspection permissions](#optional-mcp-inspection-permissions)
- [Review signed helper evaluations](#review-signed-helper-evaluations)
- [Preview a model comparison](#preview-a-model-comparison)
- [Review an external helper](#review-an-external-helper)

## Try Qwen in the Mac app

This small model is a convenient first chat on Apple silicon. The test used
Ollama 0.35.1 with a 512-token context. Use a trusted local service with cloud
forwarding disabled. The app needs offline mode off to contact that service.
Your prompts go to Ollama. Keep sensitive information out of the test.

1. In **Browse**, choose **Qwen 2.5 Instruct** marked **0.5B · Q4_K_M · GGUF**. The card opens the tested revision from Qwen.
2. Check that `qwen2.5-0.5b-instruct-q4_k_m.gguf` is selected and choose **Review download**. The tested revision was `9217f5db79a29953eb74d5343926648285ec7e67`. The weights, license and model card total about 491 MB. Check the peak space requirement before approving. [Pin the revision from the CLI](SOURCES.md#select-files-and-pin-a-revision) if the current revision differs.
3. On the download receipt, choose **Check Ollama or LM Studio**. Select **Ollama**, leave **Copy to this Mac** selected, enter `512` for the context and choose **Estimate space**. Follow the steps to [import a separate copy into Ollama](#import-into-local-ollama). Keep the tag on the import receipt. The provider copy uses additional disk space.
4. Choose **Manage Ollama memory**, check that the tag matches and [load the model](#load-or-unload-an-ollama-import) with a context of `512`. Then select **Chat with Ollama** and review the address before starting chat.
5. Ask “What is the capital of France? Reply with just the city name.” The test returned Paris. When finished, choose **End chat and manage memory**, then **Unload from memory**. Unloading leaves both files on disk.

Already closed the receipt? Open the copy in **My models** and choose
**Check files**. After **Files matched**, choose **Check Ollama or LM Studio**.
Opening this form does not select a provider folder or contact a service.

You can also use **SmolLM2 · 135M · Q8_0 · GGUF** from bartowski.
Select `SmolLM2-135M-Instruct-Q8_0.gguf` and follow steps 3–5 with
its own tag. The separate SmolLM2 Safetensors card is for archiving.

For **DeepSeek R1 Distill · 1.5B · Q4_K_M**, select Unsloth’s
`DeepSeek-R1-Distill-Qwen-1.5B-Q4_K_M.gguf`. Steps 3–5 also work with
that copy. Both models answered the question after import in the Mac
app and again in two fresh chats using the existing copy. The 512-token
context is for this short test. Check memory requirements again for longer conversations.

For **Qwen3.5 2B**, open **Browse** and select **Qwen 3.5 · 2B · Q4_K_M · GGUF**.
Review Unsloth’s `Qwen3.5-2B-Q4_K_M.gguf` and approve the download.
If you already saved it, use **Drives → Manage → Local AI helpers → Find verified copy** instead.
Follow steps 3–5 with that copy. The pinned file answered the same question
after import and in two fresh chats on Apple silicon.

To try [Ask Ollama](#ask-ollama), load the import and first ask “What is
the capital of France?” with inventory off. Check that the result shows
no inspections. For a separate inventory question, use an 8,192-token
context if the memory check allows it. In a vault with one confirmed
model, try “What is the exact model ID of my only saved model? Give only
the ID.” Allow inventory for that question. Under **Inventory checks
performed**, look for **Listed saved models**. Compare the answer with
the **Model ID** above it. That ID identifies the model running the
request, so this comparison works only when it is the sole saved model
in the vault. Choose **Ask again** to start with inventory off.

These steps use the model you selected. Automatic helper selection still
requires separate evaluation.

If a check stops, verify the model size, selected tag, context and service
version. A successful file check alone does not establish compatibility.

## Compare a provider weight without importing it

Use a confirmed model with one GGUF weight file that fits this computer. If you have the original GGUF but saved it for preservation only, [import the folder for chat checks](SOURCES.md#import-a-local-gguf-for-chat-checks). The original archive stays unchanged. If the readiness report says the selected copy is for preservation only, look for **Check another copy for chat**. Select the matching copy by ID to check it separately. Only the context length carries over. Selecting a copy does not start a model.

### In the Mac app

1. In **My models**, open the model and choose **Check Ollama or LM Studio**.
2. Choose the app and, optionally, a context length. For LM Studio, choose **Copy to this Mac** or **Use the connected drive**.
3. Choose **Estimate space** to check storage without searching the library. To compare existing files instead, choose **Find models** for the standard library or **Choose folder** for a custom location. Search by model or folder and select the entry to compare.

**If the model needs too much memory**, choose **Estimate memory**, leave the device field blank to use this Mac, then choose **Calculate estimate**. If a smaller context is available, choose **Check with fewer tokens**. Review the suggested token count and choose **Check this model**. A shorter context leaves less room for the conversation. If the model fits, choose **Check Ollama or LM Studio** and select the local copy again. These checks do not contact a provider or load the model.

**Already imported into Ollama?** Choose **Find and verify my Ollama copy…** and select the models folder containing `manifests` and `blobs`. If the search completes and finds one likely copy, Reliquary AI checks its weights against the vault. With multiple possible copies, no match or an incomplete search, choose an entry yourself. Verification works offline and leaves Ollama’s memory unchanged.

To choose manually from the start, use **Find models** or **Choose folder**, then **Find likely copies of this model** to bring possible copies to the top. This option appears when the library contains a Reliquary AI tag. If you kept the receipt, you can also paste the full tag with or without `:latest`.

The lookup compares the size and SHA-256 listed in up to 256 local Reliquary AI manifests. It skips unreadable manifests and those larger than 64 KiB. A **Possible copy** label is only a suggestion. Select an entry to check the actual files. If the search is incomplete, the other entries remain available for manual selection.

**Already know the LM Studio model folder?** Choose **Check one LM Studio model folder…**. For a file at `Models/Publisher/Model/model.gguf`, pick `Model`. Reliquary AI compares that folder directly without listing other models or contacting LM Studio. If you want to browse the whole library, choose **Choose folder** and pick `Models` instead.

**A match means the selected weights have the same SHA-256.** The app checks the files offline. It cannot tell whether that model is loaded or whether chat works. A mismatch leaves both copies intact. The connected-drive estimate assumes you keep the vault attached when a separate copy is absent. This check creates no links, imports no files and sends no prompts.

### From the command line

For a GGUF imported through Reliquary AI, replace `MODEL` with the model ID from `rlq list` and give the absolute path to your Ollama models folder.

```sh
rlq run MODEL --engine ollama --provider-folder /path/to/models --find-copy --dry-run
```

This checks the weight bytes locally when exactly one import matches the saved size and fingerprint. It stops if the search is incomplete or several tags match. To see the possible copies, use one of these commands for the standard library or a custom folder.

```sh
rlq add --discover --source ollama --for-model MODEL
rlq add /path/to/models --discover --source ollama --for-model MODEL
```

Discovery reads local manifests and leaves both copies unchanged. In JSON output, `partial: true` indicates an incomplete search and `verified: false` means the files still need checking. Use the returned folder and item in the Ollama command below.

With no folder specified, `rlq run --dry-run` skips the provider weight scan. To compare bytes, choose the exact
external model folder for LM Studio or the models root and relative
manifest for Ollama.

```sh
rlq run MODEL --dry-run --engine lmstudio --provider-folder /path/to/model
rlq run MODEL --dry-run --engine ollama --provider-folder /path/to/models --provider-item manifests/registry.example/user/model/latest
```

The check reads model bytes and compares SHA-256. A match confirms the
weight bytes only. Templates, settings and provider versions can still differ.

For LM Studio, expand the checksum details to compare the vault file with
the selected file. If there is no single GGUF to compare, only the vault
checksum appears. When a copy might be needed, the preview shows the proposed
repository `reliquary/<model-id>` and estimates the extra weight storage.
Add `--connected-drive` to preview a link instead. A link requires the drive
to stay attached. Both modes are previews. Neither creates a folder, copies
a file or runs LM Studio.

On Apple silicon, Reliquary AI checks the `ollama` command and its
`llama-server` runner in `/Applications/Ollama.app/Contents/Resources`.
The preview shows the tested version (`tested_cli_version` in JSON) only
when both files match the tested build. It runs neither file and makes no
connection. Verify the running service separately.

**If Ollama updates during a session**, check the service and loaded model
again. Replacing either executable can invalidate an open review or chat,
even if you reinstall the same version. Repeat the file comparison and
approve a new request. For a pending memory change, check Ollama’s current
state before retrying.

## Ask a running app for its model list

After [comparing the local weights](#compare-a-provider-weight-without-importing-it), you can check whether an already running service reports a matching model and context length. This is optional. Skip it if you only want to verify the files.

1. Confirm that you trust the service listening on the address below. Reliquary AI cannot authenticate a service by its loopback address. It might log or forward the request.
2. In the comparison result, choose **Check the running app’s inventory**. Review the model ID, context and request. To stop here, choose **Cancel**.
3. Type the displayed address exactly and choose **Request inventory**. This allows one request for the model list. No prompt, credential, model name or file goes to the service. The comparison happens in Reliquary AI.

| App | Address to confirm | What must match |
| --- | --- | --- |
| LM Studio | `127.0.0.1:1234` | One GGUF in the local `publisher/model` folder and one reported loaded instance with the expected publisher, model key, format, file size and context. |
| Ollama | `127.0.0.1:11434` | A [Reliquary AI import](#import-into-local-ollama) with the exact `reliquary/ID:latest` tag, manifest digest and context. |

If the option is missing, check that offline mode is off, the weights match and the selected library entry meets the requirements above. The choice expires after five minutes or when you cancel, change the selection or try to use it. Repeat the comparison to try again.

If the review expires, choose **Recheck Ollama copy** or **Recheck LM Studio folder**. Check the context and select the folder again. You’ll need to enter any question and confirmation again. If you requested a load or unload, check the running app’s inventory before deciding whether to repeat it.

If LM Studio reports one matching model with a different context size, choose **Adjust to reported size**. The new comparison uses the reported token count. Choose the local copy again and review it. Adjusting the form sends no request and carries over no permission. Asking a question still requires separate confirmation.

If Ollama 0.35.1 on Apple silicon reports the right import with a different context size, choose **Adjust to reported size**. For example, you might have selected 512 tokens while Ollama is using 4,096. This opens a new comparison with 4,096 filled in. Select the local copy again and review the result before choosing **Manage Ollama memory** to unload it. Adjusting the form makes no request to Ollama.

On Apple silicon with a matching Ollama 0.35.1 import, you can choose **Manage Ollama memory**, **Ask Ollama** or **Chat with Ollama** directly from the result. Confirm the new action separately. You have the remainder of the original five minutes to continue. Closing the result or choosing **Change selection** clears the selection. For LM Studio, the check ends at the inventory report. To [ask LM Studio a question](#ask-lm-studio-on-apple-silicon), start again from a file comparison.

A successful response describes what the service reports. It cannot prove which bytes are loaded, where the model runs or whether chat works. Reliquary AI does not start a provider, load a model or open a chat during this check.

## Check what LM Studio reports as loaded

With the HTTPS build on macOS or Linux, select a confirmed chat GGUF and a separate provider folder named `publisher/model` containing only that matching GGUF. Start your trusted LM Studio server separately. Replace `MODEL` and the folder below.

```sh
rlq run MODEL --engine lmstudio --provider-folder /path/to/publisher/model --check-loaded
```

Check the model ID and address, then type `127.0.0.1:1234` to allow a single read of the [LM Studio model list](https://lmstudio.ai/docs/developer/rest/list). Press Enter to cancel. You can first add `--dry-run` to limit the check to local files. The live check requires interactive approval and refuses offline mode.

Reliquary AI compares the local file with your archive and checks the reported publisher, model key, format, size and loaded context. If only the context differs, the check fails and suggests the reported size. Verify that number in LM Studio, then repeat the command with the suggested option, for example `--context 4096`. Confirm the address again. A changed profile, model pin or weight file invalidates the review. The server does not attest the loaded file’s digest. [LM Link can serve requests remotely](https://lmstudio.ai/docs/developer/core/lmlink) even through a local address. This check sends no prompts, loads no weights and leaves chat disabled.

## Import into local Ollama

The HTTPS build on Apple silicon requires both executables from the tested Ollama 0.35.1 build.
Start your trusted local service separately. Confirm it listens on
`127.0.0.1:11434`, cloud forwarding is disabled and the folder is its
existing private models root on APFS with a user-owned `blobs` directory.
The service can keep or forward weights. Its version response cannot authenticate the listener or establish
the folder it uses. Only proceed if you trust it with the full model.

Choose one intact, confirmed single-file chat GGUF that fits the host.

### In the Mac app

1. Open the model in **My models** and select **Check Ollama or LM Studio**.
2. Select **Ollama** and **Estimate space**. If you might already have the model, choose **Find an existing copy…**. Pick the Ollama models folder. If the search finds exactly one matching Reliquary AI import and finishes scanning, the app checks its weights automatically. Otherwise, select a copy to check. This works offline and keeps the context length from the estimate. If the weights match, skip the import. To [manage the existing copy](#load-or-unload-an-ollama-import), run the check with offline mode off and review the service address.
3. For a new copy, select **Choose Ollama models folder** and pick the service’s models root. If you can’t see it in Finder, press **Command-Shift-G** and enter its path.
4. Check the context length from your estimate, folder, new tag, weight digest and peak space. Cancel is selected by default. To proceed, type `127.0.0.1:11434` exactly and choose **Import into Ollama**.
5. Keep the drive connected until verification finishes. On the receipt, choose **Manage Ollama memory** to check the new tag and compare its weights offline. This can take a while for large models. Review the context length before confirming a load. If you close the receipt or the shortcut is unavailable, use the displayed tag to [find the model again](#load-or-unload-an-ollama-import).

If the folder button is missing, check that offline mode is off, the storage estimate found a supported GGUF and the tested Ollama version appears. A library comparison offers different actions. Return to the estimate to start a new import.

### From the terminal

Set `STORE` to the absolute models root and replace `MODEL` with its
Reliquary AI model ID. Check the destination tag, copy size and peak storage before
approving. The dry run makes no connection. Use the same context length
you checked earlier in both commands. The example uses 512 tokens.
Omit `--context` from both commands to use the default fit estimate.
Importing copies the weights. Loading them into memory is a separate step.

```sh
rlq --json import-ollama MODEL --provider-folder "$STORE" --context 512 --dry-run > import-plan.json
rlq --apply-plan import-plan.json --yes import-ollama MODEL --provider-folder "$STORE" --context 512
```

### What happens after approval

Both interfaces check the store before staging and again before
upload. Each check creates a fresh 32-byte random blob and removes it
after checking whether the service can see it. A mismatch stops the import.
This helps detect a wrong folder, even for an empty collection. It cannot
authenticate the listener. A crash may leave the temporary blob behind.

Reliquary AI then sends a verified private copy to Ollama. The original
stays in the vault. The result names the new `reliquary/<plan-id>` tag
after matching the tag digest to the stored manifest and checking the
blobs and original. If the app closes during import, the worker stops when
it detects the disconnect. Ollama may already have saved data. Check the
tag in Ollama before making a fresh plan. Your vault copy stays available. Offline mode disables importing into Ollama. No inference runs.

### Check an interrupted import

If **Check this tag locally** appears, choose it within five minutes and select the same Ollama models folder. The app checks the tag shown on the interrupted import against the verified vault model. It reads local files only. It does not retry the import or contact Ollama.

A match means the tag’s weights match your saved copy. To use it, [compare the existing copy](#chat-with-an-already-loaded-ollama-import) and review any load or chat request separately. An inconclusive check can still mean files are present. Inspect the tag in Ollama before approving another import. Avoid deleting shared files from the models folder.

## Load or unload an Ollama import

On Apple silicon, start the trusted Ollama 0.35.1 service separately with cloud forwarding disabled. Check that it uses your private models folder and listens at `127.0.0.1:11434`. Keep the vault connected. This action contacts the service, so offline mode must be off.

### In the gallery

1. In **My models**, open the saved GGUF and choose **Check Ollama or LM Studio**.
2. Choose **Ollama** and enter the context length in tokens. To unload, use the current loaded context.
3. Under **Compare with an existing model**, choose **Choose folder** and select the Ollama models root. Select the entry for your imported `reliquary/<plan-id>` tag.
4. After the weights match, choose **Manage Ollama memory**. Check the path, tag and context. Select an action and type its confirmation exactly.

   | Action | Confirmation | Effect |
   | --- | --- | --- |
   | Load into memory | `LOAD 127.0.0.1:11434` | Requests five minutes of idle time. Loading can displace other models. |
   | Unload from memory | `UNLOAD 127.0.0.1:11434` | Releases the model from memory. Other sessions may be interrupted. Both copies stay on disk. |

5. Select **Apply memory change**. After a verified load, choose **Chat with Ollama** to review chat access separately.

The app checks what Ollama reports before making a change. If the model is already in the requested state, the app skips the change. No prompt is sent. **Stop request** stops waiting but cannot undo a change the service already made. If the app closes or loses contact, check Ollama before retrying. Reliquary AI does not repeat the request automatically. A loaded status does not establish that the model can generate text.

### Manage memory from the terminal

Use the vault model ID from `rlq list` for `MODEL`. Set `STORE` to the absolute path of
Ollama’s models folder. Use the same context length for loading, chatting
and unloading. The example uses 4096 tokens.

```sh
rlq ollama-memory load MODEL --provider-folder "$STORE" --find-copy --context 4096 --dry-run
rlq ollama-memory load MODEL --provider-folder "$STORE" --find-copy --context 4096
```

If you have more than one matching import, replace `--find-copy` with
`--provider-item manifests/registry.ollama.ai/reliquary/PLAN_ID/latest`
using the plan ID from the import receipt. Use that same item for chat and
unload. Each invocation checks the files again, so confirm the displayed tag
before proceeding.

The dry run compares local files without contacting Ollama. For the live
command, review the model ID, tag, manifest digest, context and service
address. Type `LOAD 127.0.0.1:11434` to proceed or press Enter to cancel.
Loading can evict another model. [Start a chat](#chat-in-a-terminal-or-browser)
while the model is loaded.

If you forgot which context size you used, check the running service on
Apple silicon with Ollama 0.35.1. Supply a valid context for comparison.

```sh
rlq run MODEL --engine ollama --provider-folder "$STORE" --find-copy --context 4096 --check-loaded
```

Review the import and type `CHECK 127.0.0.1:11434` for one inventory request.
Press Enter to cancel. If Ollama reports a different size, use the reported
number in your next chat or unload command. If the model is absent, there
is nothing to unload. The check sends no chat message and leaves memory
unchanged. Adding `--dry-run` checks only the files.

To free memory after chatting, run the following command and type
`UNLOAD 127.0.0.1:11434` when prompted. Unloading can interrupt other
sessions. Both copies remain on disk.

```sh
rlq ollama-memory unload MODEL --provider-folder "$STORE" --find-copy --context 4096
```

Each live action needs its own terminal confirmation. If you interrupt a
request or lose the connection, check the model in Ollama before trying
again. The service may already have made the change.

## Chat with an already loaded Ollama import

On the same supported build, independently verify the local service,
disable cloud forwarding and [load the exact imported tag](#load-or-unload-an-ollama-import) first.
Use its actual context length. The service can keep or forward prompts
and earlier turns even when Reliquary AI history is off. The [Qwen walkthrough](#try-qwen-in-the-mac-app) covers one tested combination. Other models and provider builds may behave differently.

### Chat in the Mac app

1. Open the saved GGUF in **My models** and choose **Check Ollama or LM Studio**.
2. Select **Ollama**. Enter the loaded model’s **Context length in tokens**.
3. Under **Compare with an existing model**, select **Choose folder** and pick the private Ollama models root. Select the entry for your imported tag.
4. After the weights match, choose **Chat with Ollama**. Check the library path, tag and context. Confirm that you trust the service with each message and the conversation so far. Type `127.0.0.1:11434` and select **Start chat**.
5. Type a message and select **Send** or press **Command-Return**. Replies appear as plain text after the full response passes validation. A reply with recognized inline reasoning tags is discarded. **Stop and clear** interrupts a reply and ends the session. **Close and clear** also discards unsent text.
6. To switch topics after a reply, choose **Clear and start new chat**. This immediately clears the conversation and any draft. Review the model and type the address again to start with an empty chat. Cancelling leaves the old conversation cleared.
7. To ask a question without sharing the chat, choose **End chat and ask a separate question**. This clears the conversation and draft. The new question starts with no vault access. Review the permissions and confirm the address again.
8. To free memory after a reply, choose **End chat and manage memory**. This clears the conversation and any draft, then rechecks the saved model locally. Select **Unload from memory** and confirm the request to release the model. Closing the chat alone leaves Ollama in control of when it releases memory.

If Ollama has released the model since you loaded it, choose **Review loading this model** when the check reports it is missing from memory. Check the tag and context, then type `LOAD 127.0.0.1:11434` to approve loading only. You can cancel without loading anything. Start chat separately once the model is loaded.

The Mac app keeps this conversation in memory only, even if history is enabled. Sessions last up to an hour or 16 turns. Each message can use up to 8,192 UTF-8 bytes. If the encoded conversation exceeds 512 KiB, the app hides the message box and keeps the replies visible until you clear the chat or the session expires. Read or copy what you need before starting a new chat. If the session expires or the model changes, compare it again before reconnecting. Clearing the window cannot remove data already sent to Ollama.

If you see a warning that Reliquary AI couldn't confirm the session ended, quit and reopen the app before starting another chat. Check Ollama separately if you also want to unload the model.

If you don’t see **Chat with Ollama**, confirm you have the tested Apple silicon build, offline mode is off and you selected a matching Reliquary AI import. If the connection fails, check that the models root is private to your user, the drive is connected and the tag and loaded context still match. Starting chat does not start Ollama or load the model.

### Chat in a terminal or browser

Use the vault model ID and the same models folder you used to load the model.
Run in a private terminal. Omit `--browser` for terminal chat. When several
imports match, [specify the exact item](#manage-memory-from-the-terminal).

```sh
rlq run MODEL --engine ollama --provider-folder "$STORE" \
  --find-copy --context 4096 --no-history --browser
```

Check the tag and type the displayed service address to allow this
session. Open the one-time browser link privately within one minute.
Use the tab that opened the link. The server checks both its private
cookie and a second value kept in that page. Reloading the page loses
that value. Stop the session in the terminal and start a new one to reconnect.
End the session on the page or press Ctrl+C in the terminal. Closing the
tab alone may leave the listener running until the one-hour limit.
Terminal chat accepts `/help`, `/new`, `/save` and `/quit`. After 16 replies
or when the conversation exceeds 512 KiB of encoded history, the terminal
warns you before the next prompt. You can still use commands. Use `/new`
to clear the conversation and start again. To save a
conversation, enable local history before starting, omit `--no-history`
and approve the requested save in the terminal. Clearing the page only
clears the displayed conversation.

A saved conversation can use up to 2 MiB, including JSON formatting. A long reply with many quotation marks or line breaks can exceed that limit even when the text fits on screen. If this happens, the browser disables saving and the terminal declines `/save`. You can still read or copy the replies before clearing the chat.

To delete a local copy in the Mac app, open **Drives → Saved chats → Review saved chats**.
Choose **Review deletion** beside the saved or interrupted chat. Check its ID
and size, type the exact chat ID and choose **Delete this chat permanently**.
You can also [delete a single chat from the terminal](CLI.md#delete-saved-chats).
This leaves other chats and any provider copies alone.

## Ask a local provider

If a model includes recognized reasoning tags in its answer, Reliquary AI
discards the reply. Ask can retry once without passing the rejected text
back to the model. If this keeps happening, try a model that returns a
plain answer separately from its reasoning.

For a collection estimate, allow inventory access and give a storage
budget and goals in the same question. For example, “What could I save
for coding and writing in 64 GB?” Use whole numbers from 1 to 4,096 GB.
You can also write 1 TB through 4 TB, with 1 TB equal to 1,000 GB.
If the model supplies a size missing from your question, Ask rejects the
estimate before it reads the vault for that calculation. Check the size
and goals in the result before relying on it.

Ask requires a complete text reply. Ollama must report `done: true` and `done_reason: "stop"`. LM Studio must return one choice with `finish_reason: "stop"`. If the provider omits the stop reason, reports a length limit or sends conflicting completion details, Reliquary AI discards the response and stops without retrying it. The provider may already have received the question. Check the loaded model and context before trying again.

### Ask one question in the Mac gallery

Choose the least access that answers your question. These options work with both local providers. Each applies to one question, including any follow-up checks within that exchange. Changing the question or access option clears the confirmation and any earlier preview.

Before sending, choose **Preview first checks** to see which checks the model could request first. The preview stays on your Mac. It sends nothing to the provider and performs none of the listed checks. With **Full read-only inventory**, a listing can give the model IDs it can use for further checks. Choose a narrower option to prevent that. If a vague question shows no initial checks, try asking “Which models are saved?” or “How much drive space is free?”

| Mac app | Terminal flag | What the service can request | Confirmation prefix for the app, `ollama-ask` and `lmstudio-ask` |
| --- | --- | --- | --- |
| **Question only** (default) | None | No vault checks | `ASK` |
| **Saved models only** | `--allow-models` | Confirmed model IDs and sizes on this drive | `MODELS` |
| **Drive space only** | `--allow-drives` | Free bytes on the selected drive | `DRIVES` |
| **One cached download estimate** | [`rlq ask --cached-save-only PLAN_ID`](#estimate-one-pending-archive-without-sharing-inventory) | The selected archive’s original estimate | `ESTIMATE` (Mac app) |
| **Full read-only inventory** | `--allow-inventory` | Both listings, fit estimates, integrity checks and change previews | `INVENTORY` |

For example, to ask Ollama how much space remains, choose **Drive space only** and type `DRIVES 127.0.0.1:11434`. The model cannot request the list of saved models with this permission. The question itself is always shared, so leave out private details.

#### Ask LM Studio on Apple silicon

Start LM Studio yourself and load the local model. **Check the service before sharing anything.** LM Link can forward requests to another computer and the service can log them. A loopback address alone cannot prove where the model runs.

1. In **My models**, open the saved GGUF. Choose **Check Ollama or LM Studio**, select **LM Studio**, enter the loaded context length and [compare the library folder](#compare-a-provider-weight-without-importing-it).
2. From the matching result, choose **Ask LM Studio**. This requires a private model folder owned by you, with no group or other access, and a single matching GGUF. Offline mode disables Ask.
3. Enter one question. Choose **Question only** for a general question and type `ASK 127.0.0.1:1234`. To let the model request read-only inspections of your vault, select **Full read-only inventory** and type `INVENTORY 127.0.0.1:1234`. This can share drive and model IDs, sizes, estimates and previews with the service.
4. Choose **Send question**. Reliquary AI checks the loaded instance before and after each exchange, including retries. If the instance changes, the reply is discarded. Stopping cannot recall data already sent. If the app closes, it discards the pending reply. Reopening the app does not resend your question.

Each question uses a fresh comparison. The app keeps no chat history, grants no permission to apply changes and offers no LM Studio memory controls.

#### Ask Ollama

1. [Load your verified Ollama import](#load-or-unload-an-ollama-import) and choose **Ask Ollama**. If the model is already loaded, you can also start from a matching **Check Ollama or LM Studio** result.
2. Enter a single line of up to 2,000 characters. For a general question such as “What is GGUF?”, keep **Question only**. Type `ASK 127.0.0.1:11434`.
3. For a question such as “Which saved models fit in 8 GB?”, choose **Full read-only inventory** and type `INVENTORY 127.0.0.1:11434`. Changing the option clears your previous confirmation. The model can request up to six checks, including a full read of a saved file. The service can receive model and drive identifiers, sizes, fit estimates and change previews.
4. Choose **Send question**. Check the list of inspections below the reply. Treat the answer as advice. The model cannot approve or apply any changes.

If the model uses all six steps without answering, **How the six steps were used** shows how many checks finished and how many replies Reliquary rejected. A preview can count as a completed check even if the proposed change is blocked or needs approval. No change has been applied.

Choose **Ask again** to start fresh after any result. If Ollama asked for clarification, include the details in your new question. Each question starts blank with inventory access off. For example, try “Does my saved Qwen model fit in 8 GB?” and enable inventory access for that question.

Reliquary AI keeps the exchange out of chat history. Ollama may retain or forward what it receives. Stopping the request cannot recall a question or data already sent. Opening a chat or managing memory from the result requires a fresh decision. A new chat starts without the question and answer.

### Ask a verified Ollama import from the terminal

Use `rlq ollama-ask` on Apple silicon to compare an Ollama import against
your saved model before asking one question. You need the HTTPS build and
the [tested Ollama installation](#import-into-local-ollama). Leave the
question out of the command to keep it out of shell history and process
listings. You can still put a quoted question immediately after `MODEL`.

Replace `MODEL` with the model ID from `rlq list` and set `STORE` to the
absolute path of Ollama’s models folder. This preview stays offline and
sends nothing to Ollama. It won’t ask you to enter a question.

```sh
rlq ollama-ask MODEL \
  --provider-folder "$STORE" --find-copy --context 4096 \
  --allow-drives --offline --dry-run --json
```

If the search cannot identify one import, replace `--find-copy` with
`--provider-item manifests/registry.ollama.ai/reliquary/PLAN_ID/latest`.
Use the import receipt’s plan ID for `PLAN_ID`.

For a live question, [load the exact import](#manage-memory-from-the-terminal)
first. Use its loaded context length in place of `4096`. Verify the local
service independently and turn off cloud forwarding. Matching files and
a loopback address cannot identify the listening process.

```sh
rlq ollama-ask MODEL \
  --provider-folder "$STORE" --find-copy --context 4096 --allow-drives
```

At the hidden prompt, enter one line of up to 2,000 characters, such as
“How much space is free on this drive?” The terminal hides what you type.
Press Enter on a blank line or press Ctrl+C to cancel.

Before approval, **First-turn checks** shows the checks available for this question. For example, `list_drives` lets the model request free space. The full grant still applies to later turns. If `list_models` returns model IDs under full inventory access, the model can request additional checks on those IDs.

Check the model, tag, context and permission before typing the exact phrase.
For this example, type `DRIVES 127.0.0.1:11434`. Choose at most one flag.

| Permission | Type to confirm |
| --- | --- |
| Question only, no flag | `ASK 127.0.0.1:11434` |
| `--allow-models` | `MODELS 127.0.0.1:11434` |
| `--allow-drives` | `DRIVES 127.0.0.1:11434` |
| `--allow-inventory` | `INVENTORY 127.0.0.1:11434` |

The [same permissions as the Mac app](#ask-one-question-in-the-mac-gallery)
apply for one question. Reliquary AI saves no chat history. Ollama can keep
or forward what it receives. Each live request needs fresh terminal approval.

### Ask LM Studio from the terminal

The HTTPS build includes `rlq lmstudio-ask` on Apple silicon Macs and on
Linux x64 and ARM64. It compares a local GGUF with your vault copy before
sending one question. **Live LM Studio qualification is still pending.**
The automated test uses a simulated service. Try a non-sensitive question.
Omit the question from the command to keep it out of shell history and
process listings. A quoted question immediately after `MODEL` also works.

Use the confirmed model ID from `rlq list` for `MODEL`. Set `DIR` to the
absolute path of your private `publisher/model` folder containing just the
matching GGUF. Only your user should have access. Supply this folder
directly. The Ollama options `--find-copy` and `--provider-item` do not apply.

First preview the comparison and permissions. This skips question entry
and makes no connection to LM Studio.

```sh
rlq lmstudio-ask MODEL \
  --provider-folder "$DIR" --context 4096 --allow-models --offline --dry-run --json
```

For a live request, start LM Studio and load the model yourself. Substitute
its loaded context length for `4096`. Check the service at `127.0.0.1:1234`
independently. A local address cannot identify the listener, and LM Link
can forward a request to another computer.

```sh
rlq lmstudio-ask MODEL \
  --provider-folder "$DIR" --context 4096 --allow-models
```

At the hidden prompt, enter one line of up to 2,000 characters, such as
“How many models are saved?” Press Enter on a blank line or press Ctrl+C
to cancel.

At the separate approval prompt, review **First-turn checks**, the model, context, address and
[permissions](#ask-one-question-in-the-mac-gallery). Choose at most one flag. For this example, type
`MODELS 127.0.0.1:1234` to share confirmed model IDs and sizes.

| Permission | Type to confirm |
| --- | --- |
| Question only, no flag | `ASK 127.0.0.1:1234` |
| `--allow-models` | `MODELS 127.0.0.1:1234` |
| `--allow-drives` | `DRIVES 127.0.0.1:1234` |
| `--allow-inventory` | `INVENTORY 127.0.0.1:1234` |

Reliquary AI checks the reported loaded instance before and after each
exchange. A change discards the reply. Review any inspections separately
from the model’s answer. Each question needs a fresh comparison and approval.
Reliquary AI saves no chat history. LM Studio can keep or forward what it receives.

### Ask from the terminal

The general `rlq ask` command selects a model by provider name. It works
independently of the vault comparisons in `ollama-ask` and `lmstudio-ask`.

Use an already loaded model and a service you trust. Check the exact model identifier and port in your local service. Run a preview first. Compare **First-turn checks** with the full permission list. In JSON, `first_actions` shows the initial choices and `permitted` shows the maximum grant. Neither list means a check has run.

```sh
rlq ask "How many models are saved?" --with ollama --local-model demo:latest --disclose-to 127.0.0.1:11434 --allow-models --dry-run
rlq ask "How many bytes are free?" --with lmstudio --local-model owner/demo --disclose-to 127.0.0.1:1234 --allow-drives --dry-run
rlq ask "Which saved models fit?" --with ollama --local-model demo:latest --disclose-to 127.0.0.1:11434 --allow-inventory --dry-run
rlq ask "What is a GGUF file?" --with lmstudio --local-model owner/demo --disclose-to 127.0.0.1:1234 --dry-run
```

Replace the example identifiers. Removing `--dry-run` sends the request to the selected local port. The provider can log or forward it. Disable cloud features and verify the listener first. Reliquary AI checks the [Ollama running models](https://docs.ollama.com/api/ps) or [LM Studio loaded instances](https://lmstudio.ai/docs/developer/rest/list) before each prompt and after each response. Remote-service fields anywhere in the provider inventory or reply, conflicting model names and malformed provider envelopes stop the dialogue. The check applies to structured fields, leaving ordinary answer text alone. A change in the selected model, vault generation, private profile or approved inspection location also stops the dialogue. Start a new request after resolving the change. The model checks rely on the provider's own report. No credential, proxy, redirect or automatic fallback is used. Offline mode refuses this connection.

For LM Studio, Reliquary AI compares the selected model’s full inventory entry across the request. A change to its variant or context stops the conversation, even if the instance name stays the same. Check the settings and start a fresh question.

If Ollama reports the loaded model’s context length, `ask` keeps that setting. For example, a model loaded with a 512-token context keeps 512 tokens even if Ollama normally starts models with 4,096. If the reported context changes during a request, Reliquary stops. Check the loaded model and context before retrying.

Choose one scope at most. Use `--allow-models`, `--allow-drives` or `--cached-save-only PLAN_ID` on its own. Each limits the provider to one kind of inspection. Only add `--allow-inventory` to share read-only details of the selected vault, including identifiers, sizes, fit estimates and change previews. Previews can read an entire model. Replies are untrusted text. No model reply can approve a change. Installed provider qualification remains pending.

With inventory access, add `--allow-log` for recent action names, `--add-from /absolute/folder` for a folder preview, or `--copy-to /absolute/backup` for a registered backup vault. Review the permitted inspections with `--dry-run`. Folder and backup paths stay in the host. Counts, sizes, warnings and identifiers can reach the provider. The host lists completed inspections separately from generated text and stops after six steps. If no final reply arrives, the summary counts inspections, rejected replies, previews requiring approval and blocked previews. Counts include repeated inspections. The suggested commands come from a fixed list of read-only CLI operations. Review any proposed changes separately.

To share progress for one job, add `--allow-inventory --allow-job PLAN_ID`. The host checks the signed request and claim against the selected vault. The provider can request the current state, phase and byte counts. It cannot select another job, receive the job or approval ID from this inspection, or cancel the job.

### Estimate one pending archive without sharing inventory

Use this when an agent has already requested approval to save a public
archive. Connect the original vault and use the same private profile.
Run `rlq approvals` to find the plan ID for a pending save. The request
must be signed and pinned to a specific revision.

To check the totals yourself, run `rlq approvals --estimate PLAN_ID` or
open **Drives → Agent jobs → Pending approvals → View cached estimate**
in the Mac gallery. This works offline without starting a model. The
figures reflect the original request. Available space and the amount
left to download may have changed. Viewing the estimate grants no
approval. The estimate becomes unavailable when the request expires
or is settled.

To ask about one estimate in the Mac app, [compare the local model](#ask-one-question-in-the-mac-gallery) and open **Ask Ollama** or **Ask LM Studio**.

1. Enter a question such as “How much space did this archive need?”
2. Choose **One cached download estimate**. The app checks pending requests on this Mac without contacting the provider or the model source.
3. Select the request by repository, revision and plan ID. Editing the question clears the selection.
4. Choose **Preview first checks**. Confirm that only the selected estimate is available. To send the question, type `ESTIMATE 127.0.0.1:11434` for Ollama or `ESTIMATE 127.0.0.1:1234` for LM Studio and choose **Send question**.

To use the terminal, replace `PLAN_ID` and
`demo:latest` below. Preview the permission first.

```sh
rlq ask "How large was the download estimate for the original archive?" \
  --with ollama --local-model demo:latest --disclose-to 127.0.0.1:11434 \
  --cached-save-only PLAN_ID --dry-run --json
```

Check that `data.permitted` contains only `plan_save`. For LM Studio,
use `--with lmstudio`, the loaded model ID and `--disclose-to 127.0.0.1:1234`.
Remove `--dry-run` when ready to send the question.

The provider receives the repository name and can inspect the cached
revision, request time, file counts and byte estimates. Keep the plan ID
out of your question. Reliquary AI keeps it and the file paths local.
The inspection cannot list other models, read drive space, contact the
source, approve the request or download files.

These are historical estimates. Check current disk space and refresh the
metadata before saving. If you also want vault inventory access, use
`--allow-inventory --cached-save PLAN_ID` instead of the single permission.

## Local MCP inspection and offline jobs

Keep the same private profile and vault connected during an MCP session. If you move or replace the profile, start a new session and review a fresh plan. Earlier vault-only requests cannot be reused for delegation or helper previews.

Keep untrusted agents confined to the stdio channel. An agent with shell, terminal or private home access could impersonate the operator. On Unix, adding `--level save --allow-inventory` lets the session retain up to 32 previews and submit a signed private request with `request_approval`. In a separate trusted terminal, run `rlq approve PLAN_ID` and review the displayed caller, vault and effects. Enter the exact ID to record a single approval. Press Enter to cancel. Approval alone makes no vault changes.

**Looking for a request you haven’t approved yet?** On Mac, open **Drives → Agent jobs → Pending approvals**. On Unix, run `rlq approvals` from the original profile. Each entry shows the plan ID, requested action, effect, network use and expiry. The list works offline and omits paths, callers and repository names.

Each page checks up to 32 request records, newest IDs first. A page can be empty if its requests expired or were already approved or declined. Use the next page when offered, for example `rlq approvals --offset 32`. If a request is unavailable, reconnect the original vault and refresh. For a job that already started, use `rlq jobs`.

Listing a request does not recheck the planned files or contact the provider. Review the current details in a trusted terminal with `rlq approve PLAN_ID`. If you don’t recognise a request, you can decline it or let it expire.

**To decline a pending request**, choose **Decline request** on Mac or run `rlq decline PLAN_ID` in your terminal. Replace `PLAN_ID` with the full ID from the list. Check the action and type the exact ID to confirm. Choose **Cancel** or press Enter on a blank terminal line to leave it pending.

Declining works offline, even for a proposed download. Reliquary AI records the decision in your private profile. That request can no longer be approved or run. The client can submit a new request. Its permissions and any running jobs stay unchanged.

On a default Unix build, start `rlq mcp --vault /absolute/test/vault --level look` through a trusted stdio client. By default the tool list is empty. Adding `--allow-inventory` discloses confirmed IDs, counts, sizes, estimates and protection warnings to that client. The `plan_check`, `plan_shrink` and `plan_remove` tools may read an entire confirmed model to calculate a preview. Preview IDs are temporary and cannot approve or apply changes. Client software may transmit those results elsewhere. Look sessions cannot apply changes or execute models. Network access is off by default. `rlq mcp --install codex --vault /absolute/test/vault --dry-run` previews the look-only registration and leaves client configuration unchanged. Review the proposed entry before removing `--dry-run`. The installer requires an existing private Codex profile (`CODEX_HOME` or `~/.codex`) and a trusted local Reliquary AI executable. It appends the tested server entry to config.toml after approval and refuses to overwrite an existing entry. The profile must be owned by you with mode 0700 and any existing settings file must be private. Close other settings editors first. Codex will know the program and vault paths. Grant `--allow-inventory` only if the client may read those results.

With inventory permission, `plan_set` accepts a size such as `250GB` and comma-separated uses such as `code,writing`. It returns coverage gaps and aggregate space estimates without file names, model IDs or repositories. Remaining bytes subtract the reserve, proposed backups and new models. A reserve shortfall means the capacity is too small even before adding data. Engine space is unknown and the separate-device estimate is independent. This preview never selects a drive, even with `--copy-to`.

Close settings editors before approving installation. If the client settings file changes or is replaced, preview the registration again, even if the visible text is identical.

For Claude Code, run `rlq mcp --install claude-code --vault /absolute/test/vault --dry-run`. Review the client, scope, arguments, permissions and vault identity before approving. The installer writes only the user-level stdio entry in `.claude.json` under the configured `CLAUDE_CONFIG_DIR` or your home directory. That directory must already be private (0700) and any existing settings file must be private, with no symbolic link or additional hard link. If using a separate profile, point both programs at the same private directory. Close the client before applying changes. Registration shares the program and vault paths with the client and makes the server available across projects. The initial tool list is empty unless you explicitly grant inventory access.

Isolated registration tests covered Claude Code 2.1.358, earlier Claude Code 2.1.153 and Codex 0.138.0 on Apple Silicon. The installer edits the settings directly without starting the client. It reports the tested version and cannot establish which version you run. The installed Codex app-server and Claude Code 2.1.358 also exercised read-only planning and separately approved local folder imports in disposable profiles. These tests used scripted inputs and a test terminal. The installer always registers look access.

### Connect a client from the Mac gallery

This connects a client to a single vault through MCP. The client can inspect what you allow. It cannot apply changes, approve requests or run models through this connection.

1. Put **Reliquary AI.app** in the location where you intend to keep it. The client will use the `rlq` command inside the app. Close Codex or Claude Code and any editors using its settings.
2. Open **Drives → Manage → Connect an AI client** on the connected vault. Select the client.
3. Leave **Allow read-only inventory access** off to register an empty tool list. Enable it if you want the client to see model IDs, sizes, estimates and previews. The client receives the program and vault paths in either case and may transmit information to its service.
4. Select **Review connection**. Check the vault ID, destination, permissions and proposed arguments. The version shown is the version tested with this adapter. Setup does not start the client or detect its installed version.
5. Type the displayed confirmation exactly and choose **Add connection**. Reopen the client and check its MCP settings for `reliquary`.

Setup changes the user profile, so the connection can be available across projects. An existing entry is never overwritten. If setup fails, check the profile permissions described above and look for an existing entry before retrying. If you move the app or vault, remove the old entry in the client’s MCP settings and review a new connection.

### Change inventory access or disconnect a client

Close the client and any settings editors. A running client can keep using an existing connection until you restart it.

In the Mac app, open **Drives → Manage → Connect an AI client → Manage an existing connection**. Select the client and choose whether to enable inventory access, disable it or disconnect. Review the current and proposed settings. Type the displayed phrase to confirm, then restart the client.

For a CLI installation, use the same executable and vault that created the connection. These examples preview changes without writing settings.

```sh
rlq --vault /path/to/vault client codex enable --dry-run
rlq --vault /path/to/vault client codex disable --dry-run
rlq --vault /path/to/vault client claude-code disconnect --dry-run
```

Replace the vault path and use either `codex` or `claude-code`. To apply the change, repeat the command in a terminal without `--dry-run` and enter the exact confirmation. These changes do not accept `--yes`.

- **Enable** allows the client to request read-only inventory details and previews. The client can share information with its service.
- **Disable** keeps the server entry and returns the client to an empty tool list.
- **Disconnect** removes only the matching server entry. Your models, vault, other connections and settings files stay in place.

Reliquary AI checks the exact program and vault paths, arguments, permissions and placement of the original entry. If the client rewrote the file, you edited the entry or the program moved, use the client’s own MCP settings to review the connection. If the file changed during approval, start a new review.

### Preview local client connections

In the Mac app, open a model and choose **Check offline chat readiness**.
When the check can select chat weights and a context window, the results
show the proposed local addresses for Codex and Claude Code. Both use the
gateway port in your settings. A warning appears below 64,000 tokens because
client instructions and conversation history also use that space.

You can review these addresses even if the runtime is missing. The preview
does not open a port, contact a client, create a key or change settings.
Repeat the check after changing the port or model.

For Claude Code, `rlq serve MODEL --for claude-code --dry-run` previews a text-only session with tools, MCP configuration and slash commands disabled. The isolated 2.1.358 and 2.1.153 clients received synthetic streamed answers through the local gateway. It discards the additional environment message sent by 2.1.358 in a single print request. The main prompt can still contain client instructions and local information. The text adapter checks the streamed reply against the requested model and token limit. Tool events, extra fields or incomplete streams interrupt the reply. Any text already displayed may be partial. Actual generation and interactive tool use remain unverified. This preview never launches a client or creates a credential.

Use `rlq serve MODEL --for codex --dry-run` to inspect the Codex routing arguments. An isolated Codex 0.138.0 client received a single synthetic streamed answer with a read-only sandbox and a disposable profile. The text adapter strips the three remaining built-in tool definitions and rejects tool calls. The client can include its instructions and working directory in the local prompt. Never treat the preview as proof of client isolation or model compatibility.

### Ask through a local client

**Availability is limited to qualified builds on Apple silicon.** The current
distribution has no approved bundled runtime for either client. You can use
the previews above today. A signed download or a matching version by itself
does not enable local questions.

Once a runtime and its client protocol have independent approval, use a
confirmed chat model in a registered vault. The launcher checks the exact
signed build of Codex 0.138.0 at `/opt/homebrew/bin/codex` or Claude Code
2.1.358 at `~/.local/bin/claude`. If an update changes the executable,
wait for qualification of that build.

1. In **Check offline chat readiness**, supply the exact runtime version and
   its independently trusted public verification key. Choose a context size.
2. When **Ask through a local client** appears, choose the client and enter
   one question. Leave out secrets and personal information.
3. Choose **Review on Mac**. Check the prompt, local address, model and
   client settings in the separate Mac dialog. Enter the displayed hash and
   choose **Send once**, or cancel. Closing the reply clears it.

In a terminal, substitute the registered vault path, full model ID, context
size, approved runtime version and verification key. This example previews
the selection and never asks for a prompt.

```sh
rlq --offline --vault "/Volumes/Travel/Models" serve MODEL_ID --for codex \
  --context 4096 --engine-version VERSION --verify-key PUBLIC_KEY --dry-run
```

Use `--for claude-code` to select Claude Code. For an eligible selection,
remove `--dry-run` and review the fresh plan in a terminal. Enter its full
hash, then one line of text. Press Control-C to stop. The client can receive
the question before a stop takes effect. Terminal scrollback may retain
both the question and the reply.

Each turn uses a temporary profile and a loopback credential. Tools,
cloud fallback and chat history are disabled. A client may add its own
instructions. Check its answer before relying on it.

### Compare two local replies

On a qualified Apple silicon build, open **Ask through a local client** and
choose **Compare with another model (optional)**. Select a different confirmed
model in the same vault. Both models must work with the same runtime, client
and context size. Two copies of the same content cannot form a pair.

Enter one question and choose **Review on Mac**. Check both model names and
IDs in order. Enter the **Pair SHA-256** and choose **Send to both**. To ask
just the first model, select **Only this model** before review.

To preview the same comparison in a terminal, replace both IDs and the
runtime settings in this command.

```sh
rlq --offline --vault "/Volumes/Travel/Models" serve FIRST_MODEL_ID \
  --compare SECOND_MODEL_ID --for codex --context 4096 \
  --engine-version VERSION --verify-key PUBLIC_KEY --dry-run
```

Remove `--dry-run` for a new interactive review. Type the **Joint plan hash**
and then your question. Each model receives the same question in a fresh
client session. The second session receives no part of the first answer.
Both replies appear together in the selected order after cleanup.
If you stop partway through, one or both requests may already have run.
A failed comparison returns no partial answer.

### Allow a scoped search or save

To authorise one external search, review the exact public term and recipient before starting the server. For example, `rlq mcp --vault /absolute/test/vault --allow-search qwen --disclose-to huggingface.co` allows `search_models` with only the term `qwen`. It grants no inventory access. The server sends the term anonymously, refuses metadata redirects, returns up to three untrusted repository IDs and caches the result for the session. A search term is visible in the launch arguments. Never include secrets. Offline mode disables the tool.

For a pinned archive, add `--allow-inventory --allow-save OWNER/REPO@COMMIT --disclose-to huggingface.co`. Replace COMMIT with the exact 40-character lowercase revision. Only that repository and commit can be passed to `plan_save`. This authorises anonymous metadata disclosure to Hugging Face, including revalidation during review. The separate approval covers the archive and file requests to approved delivery hosts. Credentials, arbitrary URLs, branches and model execution are unavailable to this tool. The worker reserves the payload plus one full retry allowance, checks the remaining balance before reopening a stream and charges bytes received across attempts. Verified checkpoints can be reused. Use offline mode to disable both network tools.

In a save session, use `apply_plan` with the approved plan ID to start a pinned archive download, offline check, move to trash, approved folder import or backup copy. Use the returned job ID with `get_job`. Only the originating MCP session can inspect or cancel the job through tools. On Linux and macOS the worker runs in its own process group and can finish after the client disconnects. From a trusted terminal, use `rlq job PLAN_ID` to check its private signed status after disconnecting. The status command never retries an action.

On macOS, open **Drives → Agent jobs** to view verified jobs across connected vaults in this profile. Choose **View job** to see the caller, plan, phase and available progress. **Refresh** reads the latest status without restarting anything. If a job needs review, check the destination vault and any unfinished work before trying again.

Choose **Transfer allowance** or run `rlq usage` on Unix to check how many bytes agents can still transfer before they need extra approval. All agent clients in this profile share 50 GB (50,000,000,000 bytes) per UTC day for downloads and copies. The remaining amount accounts for both charges and reservations. Unfinished jobs can keep bytes reserved across midnight UTC. Interrupted work may count at its full reservation if the app cannot verify how much was transferred. **Refresh** checks again offline. This view does not approve work or change the limit.

For a job that can still be stopped, choose **Stop job**, check the caller and plan, and type the displayed job ID. Refresh to confirm the final state. Work that already finished stays in place. A stop request can arrive too late once sealing begins. The gallery cannot approve new agent plans.

If you lose the plan ID after a job starts, run `rlq jobs` in the original profile. It reads up to 32 recent claims per page, newest plan IDs first. Each verified row shows the action, state, plan ID and job ID. If another page is available, use the displayed command, such as `rlq jobs --offset 32`. A disconnected vault or an unverifiable record can hide a job. Reconnect the original drive and try again. Listing does not retry jobs or grant the client access to other sessions.

To stop a detached job after the client disconnects, open a separate trusted terminal with the original profile and vault available. Replace `PLAN_ID` with the approved plan ID.

```sh
rlq job PLAN_ID --cancel
```

Check the caller and plan, then enter the displayed **job ID**. This requires interactive input. It works offline and leaves the original approval unchanged. Check `rlq job PLAN_ID` again for the final result. If sealing has started, let it finish.

Use an independently trusted local executable outside the vault. On macOS, the executable and its ancestors must be owned by root or the current user and deny group and other writes. Use `cancel_job` during preflight or while copying payloads. A `cancelling` response means the worker still needs to stop. Poll for the final state. Sealing and in-place repair cannot be interrupted through this tool. A new approved attempt can reuse verified complete files. Copies reserve the planned byte count and charge only payload bytes entering the transfer buffer, including partial attempts. After a crash the next ledger operation reconciles signed final measurements or charges the full reservation when the transfer is uncertain. A `needs_review` result calls for local inspection before a fresh plan. Keep the original profile in place until all jobs settle. A moved profile, changed host ID or unsafe usage file can leave bytes reserved until the next accounting check in the original profile. The shared limit is 50,000,000,000 bytes per UTC day. To exceed it, the operator must also type the displayed combined byte total in the separate terminal. This exception applies only to the exact request and reviewed ledger. A changed budget or UTC rollover invalidates the exception. A new review is required if another job consumes the remaining budget before dispatch.

Only an operator starting a session with `--level full --allow-inventory` can enable permanent removal requests. The `plan_remove` tool still defaults to trash. In a full session, `now: true` requests irreversible removal of one confirmed model. The terminal displays the loss warning and remembered backup evidence. Type the plan ID and then the exact model ID to approve that one action. Press Enter at either prompt to cancel. Permanent removal cannot be undone and does not guarantee secure erasure.

## Optional MCP inspection permissions

With `--allow-inventory`, the person starting a look session can also supply
these options. Each exposes additional data to the client.

- `--allow-log` exposes up to 50 recent action types in the selected vault.
- `--copy-to /absolute/backup` permits a copy preview for that registered
  destination. It discloses the mode, byte estimates and backup risk.
- `--add-from /absolute/folder` reads the local folder at startup and permits
  a preview of that exact snapshot. It discloses file count and byte estimates.

The client cannot change those paths. A changed source requires a new
session. With inventory permission, `plan_shrink` accepts a confirmed
`model_id` to inspect weight eligibility without detecting local hardware.
Supply `on` (for example `"4GB"`) and optionally `context` (for example
`512`) to estimate the weight limit and repair costs on a hypothetical
machine using the selected vault’s storage budget. A zero limit means no
positive size fits. A missing target means no budget was calculated.
The preview ID cannot authorise conversion.
None of these flags grants access to apply, execute or contact a network.

## Review signed helper evaluations

On a Mac, open **Drives → Manage → Local AI helpers** for the drive you want to check. You can see whether the candidate weights match and whether the saved entry also matches the catalog. Expand the technical details for the file size requirements and revision. This works offline without an evaluation.

When both checks pass, choose **Find verified copy** to open the saved model. If the drive holds multiple verified copies, choose one by model ID. Copies can share a content ID. You can inspect the files offline. If a copy disappears, refresh the helper list and check the drive. File verification alone does not qualify a model to answer questions.

To save a missing candidate, choose **Review helper download** while online. Check the drive, filename, revision and SHA-256. You can set a speed limit or download hours here. Choose **Review download** to request metadata from Hugging Face. Review the companion files, licence and space estimate before confirming the download to the named drive. Changed catalog details stop the review. Saving a candidate gives you a local copy. It does not enable automatic answers.

To check an evaluation, prepare the [private evaluation folder](../../evals/ask/README.md#signed-history-review) outside your vault and profile. Obtain the SHA-256 of `evaluation.json` and the observer’s public key through an independent trusted channel. Known vault signers are rejected.

1. Choose **Review a signed evaluation**. Enter the observer’s public key and the expected SHA-256.
2. Optionally open **Compare a local runtime** and enter the runtime publisher’s public key and exact installed version.
3. Select **Choose evaluation folder** and open the folder containing `evaluation.json` and `evaluation.json.sig`. Check the first-ranked candidate against the files on this drive. A candidate can rank first even if you have no local copy.

For the Unix CLI, replace the path, key and digest in this example.

```sh
rlq --offline ask "Review helper candidates" --dry-run \
  --evaluation-from /absolute/private/evidence \
  --verify-key ed25519:PUBLIC_KEY --evaluation-sha256 SHA256
```

This preview checks both candidate histories and ranks passing candidates by installed size. It shows the last three run scores, any change of evaluation environment and up to three failed cases per run. Use `--json` for the full list of failed case IDs and reasons. A high score cannot override an unsafe action or a violation of the step limit. To compare a signed native runtime with the winning history, add `--runtime-key ed25519:RUNTIME_PUBLIC_KEY --engine-version v1.2.3` using the independent runtime signer and the exact installed release. A manifest match covers the inventory only. The evaluated hardware, settings, loader and isolation still need verification.

The ordinary `rlq --offline ask "Review helper candidates" --dry-run` preview works without histories. For each missing pinned entry, the network-enabled build suggests a separate Hugging Face metadata preview with an exact revision and GGUF filename. Running that command online sends the repository and revision to Hugging Face. Compare its selected weight hash and size against the candidate in `--json` output. Review companions, licence and peak space before approving any download. The local minimum includes the weight, transfer workspace, a retry, metadata allowance and the 2 GiB reserve. Companions and the runtime can require more space.

An intact archive can contain matching bytes without designating that GGUF as its primary chat entry. Before returning either result, the preview rechecks the vault generation, local profile, model pins and file observations for the supporting archives. If an observed change invalidates the scan, request a new preview. The stricter check also verifies the repository, revision, entry path, publisher digest and chat metadata against the signed record. The preview never selects a running helper or sends the question. A ranking does not prove that a model is available, safe to run or verified on this computer.

## Preview a model comparison

Create a local task file using the [YAML example](../EXTENSIONS.md#47-compare).
Replace the sample model names with two distinct saved models.

```sh
rlq --offline compare tasks.yaml --model first --model second --repeat 2 --blind --dry-run
```

The preview counts eligible models and shows the planned responses and
maximum total output tokens for the requested set. Two tasks, two models
and two repeats would require eight responses. The preview reads local
files and sends no prompts. CLI execution remains unavailable pending a
qualified runtime. The host interface requires separate approval for a
comparison, optional local AI judging and saving a report.

## Review an external helper

On Mac, open **Drives → Manage → Preview AI data sharing** for a connected vault. Choose **Codex** or **Claude Code** and select **Preview sharing**. You don’t need to enter a question or install a client.

Leave inventory off to see the question-only scope. To see which checks could reveal your model IDs, sizes or storage estimates, include read-only inventory checks in the preview. Changing clients clears this choice. A removal preview only describes a possible change. It cannot remove a model.

The preview works offline and grants no permissions. It shows the version used for the disclosure review and a six-turn limit. The recipient is unknown, so delivery is disabled. Each request and retry would require separate approval. [Connecting an MCP client](#connect-a-client-from-the-mac-gallery) is a separate decision.

For a CLI preview, use a sample question. A shell can retain command arguments.

```sh
rlq --offline ask "What is a GGUF file?" --with claude --dry-run
rlq --offline ask "Which models fit?" --with codex --allow-inventory --dry-run
```

The preview shows the client version used in isolated tests and the inspections the helper could request. By default the inspection list is empty. Adding `--allow-inventory` includes access to identifiers, sizes and planning results. Adding `--allow-log` also includes recent action names. No prompt is printed, no client starts and nothing is sent. The version shown does not identify your installation. The CLI refuses remote delivery while the actual recipient and transport are unverified. Neither `--yes` nor an MCP registration grants disclosure permission.
