"""Build the native smoke host against the selected test profile."""
from pathlib import Path
import subprocess


def compile_host(root, env):
    test = root / "main.swift"
    host = Path("desktop/Host.swift").read_text()
    # Exercise receipt presentation with the existing disposable model. These
    # callbacks never grant approval, invoke a writer or replace the worker.
    end = "</script></body></html>"
    assert host.count(end) == 1
    host = host.replace(end, """
    // Rendering a matched snapshot in this disposable window cannot change
    // the actual worker's release policy. It must reject the proposed turn.
    window.smokeServing = async (model, key, use = 'chat') => {
      const selected = rows.find(row => row.id === model)
      const fields = {drive:active.id, model, version:'v1.10.0', context:'512', key}
      const {check,signer} = await request('runcheck', fields, null)
      if (check.report.runtime.qualification !== 'unqualified' ||
          !check.report.runtime.cache_verified || !selected.confirmed) throw Error('invalid trial')
      const runtime = check.report.runtime
      if (!qualificationNotes(runtime) || Object.values(runtime.capabilities).some(Boolean))
        throw Error('invalid unqualified approvals')
      runtime.qualification = 'matched'
      if (use !== 'diagnostic') runtime.capabilities[use] = true
      showRunCheck(active, selected, check, {...fields, signer, context:512}, () => {})
    }
    // Synthetic partial listing for the chooser only. No picker or worker request.
    window.smokeRuntimeChooser = () => runtimeInstall(active, true, {latest:{
      tag:'v1.2.3',extended:{missing:extendedTargets.filter(t=>
        !['linux-x64-cuda','macos-arm64-metal'].includes(t))}
    }})
    window.smokeConversion = (created, stale = false) => {
      if (created === null) return showConversionUncertain(active)
      const copy = rows[0]
      query = 'not-a-matching-model'
      filters = {favorite:true}
      showConversionReceipt(active, {
        id:'0193a000-1111-7000-8000-1111ccdd1234', drive:active.id,
        parent:'0193a000-1111-7000-8000-1111ccdd1235', model:copy.id,
        content_id:stale ? 'e'.repeat(64) : copy.content_id, sha256:'1'.repeat(64), bytes:512, created
      })
    }
    """ + end)
    # Observe operation names at dispatch without retaining request arguments.
    dispatch = "    let packet = data"
    assert host.count(dispatch) == 1
    host = host.replace(dispatch, "    observedOperations.append(op)\n" + dispatch)
    # Only the test host can substitute this strict, network-free transcript
    # reader. The receipt test verifies this substitution before clicking Approve.
    start_worker = "    process.standardInput = input"
    assert host.count(start_worker) == 1
    host = host.replace(start_worker, '''
    if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--vault-chat-ui" {
      process.executableURL = URL(fileURLWithPath: CommandLine.arguments[5])
      process.arguments = ["-I", "-S", "-c", """
        import json, sys
        with open(sys.argv[1]) as transcript:
            for request, responses in json.load(transcript):
                if json.loads(input()) != request:
                    sys.exit(11)
                for response in responses:
                    print(json.dumps(response), flush=True)
        if sys.stdin.read():
            sys.exit(12)
        """, CommandLine.arguments[6]]
    }
    if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--ollama-receipt" {
      process.executableURL = URL(fileURLWithPath: CommandLine.arguments[5])
      process.arguments = ["-I", "-S", "-c", """
        import json, sys
        with open(sys.argv[1]) as transcript:
            for request, result in json.load(transcript):
                if json.loads(input()) != request:
                    sys.exit(11)
                print(json.dumps(result), flush=True)
        if sys.stdin.read():
            sys.exit(12)
        """, CommandLine.arguments[6]]
    }
''' + start_worker)
    if env.get("RLQ_CHAT_SMOKE") == "1" or env.get("RLQ_LOADED_SMOKE") == "1":
        interrupt = '      stop == ["op": "interrupt"], process.isRunning\n    {'
        assert host.count(interrupt) == 1
        host = host.replace(interrupt, interrupt + '\n      observedOperations.append("interrupt")')
        # The second LM interruption loses one acknowledgement per window.
        # Deliver the real signal and let the worker retire the request first.
        signal = '      replyHandler(["result": true], nil)\n      return\n    }\n    guard !busy, message.frameInfo.isMainFrame'
        assert host.count(signal) == 1
        host = host.replace(signal, '''
      if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--provider-direct",
        observedOperations.filter({ $0 == "interrupt" }).count == 2 {
        lostLMAcknowledgement = true
        replyHandler(["error": "CHECK_INCOMPLETE"], nil)
        return
      }
''' + signal)
        # Drop only the first idle chat's successful acknowledgement, after
        # the real worker has already consumed the cancellation and replied.
        dispatch_reply = '                if let sizingRequest, response["error"] == nil {'
        assert host.count(dispatch_reply) == 1
        host = host.replace(dispatch_reply, '''
                if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--provider-loaded",
                  op == "cancel", observedOperations.suffix(2).elementsEqual(["interrupt", "cancel"]),
                  observedOperations.filter({ $0 == "interrupt" }).count == 2 {
                  guard response.count == 1, response["result"] is NSNull else { exit(10) }
                  lostLMAcknowledgement = true
                  replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                  return
                }
                if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--ollama-chat",
                  op == "cancel", observedOperations.suffix(2).elementsEqual(["ollamachat", "cancel"]),
                  !lostChatAcknowledgement {
                  guard response.count == 1, response["result"] is NSNull else { exit(10) }
                  lostChatAcknowledgement = true
                  replyHandler(["error": "CHECK_INCOMPLETE"], nil)
                  return
                }
''' + dispatch_reply)
    if "RLQ_FIXTURE_PORT" in env:
        host = host.replace("target/debug/examples/gallery", "target/fixture-gallery")
        if env.get("RLQ_REFRESH_SMOKE") == "1":
            # Supply only the estimate UI, independent of installed software.
            # The test picker cancels before any import request.
            host = host.replace(end, """
            window.smokeEstimate = id => {
              const copy = savedModel(rows,id)
              const provider = {engine:'ollama',weight_match:null,installation_checked:true,
                tested_cli_version:'0.35.1',import_approved:false,requires_drive:false,
                weight_copy_bytes:copy.total_bytes}
              showProviderReport(copy,{engine:'ollama',mode:'copy',vault_id:active.id,
                report:{model_id:id,provider,inputs:{context:512,weight_bytes:copy.total_bytes}}},
                null,()=>providerForm(copy))
            }
            window.smokeRefresh = () => reload(active.id)
            """ + end)
    elif "RLQ_SMOKE_BUNDLE" in env:
        host = host.replace(
            "target/debug/examples/gallery",
            "target/debug/Reliquary AI.app/Contents/MacOS/gallery",
        )
    test.write_text(
        host.replace(
            "app.run()", Path("tests/gallery-smoke.swift").read_text() + "\napp.run()"
        )
    )
    subprocess.run(
        [
            "swiftc",
            "-module-cache-path",
            "target/swift-cache",
            str(test),
            "-o",
            str(root / "preview"),
        ],
        check=True,
    )
