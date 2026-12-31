// Compiled only by gallery-smoke.py with an isolated profile and fixtures.
var observedOperations = [String]()
var lostChatAcknowledgement = false
var lostLMAcknowledgement = false
// Only these independent public pins can enable native import in the trial.
let trialImports: [String: (digest: String, bytes: Int)] = [
  "--ollama-qwen-import": ("74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db", 491400032),
  "--ollama-smollm-import": ("5a1395716f7913741cc51d98581b9b1228d80987a9f7d3664106742eb06bba83", 144811360),
  "--ollama-deepseek-import": ("f3bdf9cf31dee4b57ae4e455a1cb0d01b5c2c1b50d72d3112141c195506c2840", 1117321312),
  "--ollama-qwen35-import": ("aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223", 1280835840),
]
func smoke(_ host: Host) {
  let deepSeek = CommandLine.arguments.count == 5 && CommandLine.arguments[2] == "--deepseek-journey"
  let catalogQwen = CommandLine.arguments.count == 5 && CommandLine.arguments[2] == "--qwen35-catalog-journey"
  let qwen25 = CommandLine.arguments.count == 5 && CommandLine.arguments[2] == "--qwen25-journey"
  let starterJourney = deepSeek || catalogQwen || qwen25
  let journey = starterJourney || (CommandLine.arguments.count == 5 && CommandLine.arguments[2] == "--qwen35-journey")
  let receiptSteps = starterJourney ? ["list", "repository", "hub", "approve", "list"]
    : ["list", "helpers", "helperdownload", "approve", "list"]
  guard host.window.title == "Reliquary AI",
    let menu = NSApp.mainMenu?.items.first?.submenu,
    menu.items.first?.title == "About Reliquary AI",
    menu.items.last?.title == "Quit Reliquary AI"
  else { exit(6) }
  let web = host.web!
  let dir = URL(fileURLWithPath: CommandLine.arguments[1])
  let smokePrelude = """
      window.onunhandledrejection=e=>window.smokeIssue=String(e.reason)
      window.onerror=m=>window.smokeIssue=m
      const wait=async (f,attempts=500)=>{
          // Background WebKit windows can throttle each 50 ms timer to a
          // second. Wake on DOM changes too, retaining the same time budget.
          const until=performance.now()+attempts*50
          while(performance.now()<until){
              if(f())return
              await new Promise(resolve=>{
                const finish=()=>{observer.disconnect();clearTimeout(timer);resolve()}
                const observer=new MutationObserver(finish)
                const timer=setTimeout(finish,50)
                observer.observe(document,{subtree:true,childList:true,attributes:true,characterData:true})
              })
          }
          throw Error(String(f)+' '+(document.querySelector('dialog')?.innerText??'')+' '+window.smokeIssue)
      }
      const one=s=>document.querySelector(s)
      await wait(()=>one('.brand'))
      if(document.title!=='Reliquary AI'||one('.brand').innerText.trim()!=='Reliquary AI')throw Error('app name '+document.title+' '+one('.brand').innerText)
      const click=s=>one(s).click()
      """
  func check(_ body: String, arguments: [String: Any] = [:], _ next: @escaping () -> Void) {
    web.callAsyncJavaScript(
      """
      \(smokePrelude)
      const done=async()=>{
        await wait(()=>one('dialog .success'))
        click('dialog .actions button')
        await wait(()=>!one('dialog[open]')&&!one('dialog .success'))
      }
      const inspectReceipt=async(count,name)=>{
        await wait(()=>one('dialog .success')&&one('.openSaved'))
        if(!one('.savedRuntimeOffer .savedRuntimes'))throw Error('missing optional runtime review')
        click('dialog details summary')
        await wait(()=>one('dialog details pre'))
        const receipt=JSON.parse(one('dialog details pre').textContent)
        const id=receipt.model_id, drive=receipt.vault_id
        if(!id||!drive)throw Error('missing receipt identity')
        click('.openSaved')
        await wait(()=>one('.inspectSaved'))
        const tiles=Array.from(document.querySelectorAll('.tile'))
        const identity=one('dialog .identity')?.textContent
        if(tiles.length!==count||!tiles.some(tile=>tile.dataset.id===id)||
          !identity?.includes(id)||!identity.includes(drive)||(name&&one('#sheetTitle').textContent!==name))
          throw Error('details did not match the saved model and drive')
        click('.inspectSaved')
        await wait(()=>one('dialog .success')&&one('.runCheck')&&one('.providerCheck'))
        if(!one('dialog').textContent.includes(id)||one('.recoverModel'))throw Error('wrong inspection report')
        click('dialog details summary')
        await wait(()=>one('dialog details pre'))
        const scan=JSON.parse(one('dialog details pre').textContent)
        if(scan.model.id!==id||scan.vault_id!==drive||!scan.intact||!scan.integrity_matches)
          throw Error('inspection did not verify the saved copy')
        click('.runCheck')
        await wait(()=>one('.runSubmit'))
        click('.runSubmit')
        await wait(()=>one('.runResults'))
        if(!one('.runResults').textContent.includes(id))throw Error('wrong model in run preview')
        if(!name&&one('.runStatus').textContent!=='Saved for preservation only.')
          throw Error('downloaded archive offered as runnable')
        if(name&&!one('.runStatus').textContent.includes('No runtime has been verified'))
          throw Error('incorrect local chat preview')
        const closed=new Promise(resolve=>one('dialog').addEventListener('close',resolve,{once:true}))
        click('dialog > .actions > button:first-child')
        await closed
        if(one('dialog[open]'))throw Error('unexpected second refresh after opening receipt')
      }
      \(body)
      return true
      """, arguments: arguments, in: nil, in: .page
    ) { result in
      switch result {
      case .success: next()
      case .failure(let error):
        if CommandLine.arguments.count >= 3, ["--download-qwen","--download-gemma","--verified-helper","--verified-gemma"].contains(CommandLine.arguments[2]) {
          print("Helper trial failed", observedOperations)
        } else if CommandLine.arguments.count == 5, journey || ["--ollama-qwen", "--ollama-inventory", "--ollama-public"].contains(CommandLine.arguments[2]) || trialImports[CommandLine.arguments[2]] != nil {
          // WebKit exceptions can include the entire visible transcript.
          print("Public model window check failed", observedOperations)
          web.evaluateJavaScript("""
            (() => {
              const known=['PLAN_CHANGED','PLAN_EXPIRED','CHECK_INCOMPLETE','UNKNOWN_IDENTITY','INVALID_INPUT','UNSUPPORTED','OFFLINE','BUSY','INSUFFICIENT_SPACE']
              const code=known.find(k=>Array.from(document.querySelectorAll('dialog p.muted')).some(p=>p.textContent===k))
              const states=['providerError','providerResults','ollamaMemoryReview','ollamaMemoryError','ollamaLoaded','ollamaUnloaded','ollamaConversation','ollamaImported','ollamaReview','ollamaAskResult','ollamaAskError','ollamaAskReview']
              return code || states.find(c=>document.querySelector('.'+c)) || 'no matching state'
            })()
            """) { value, _ in
              print("Public window state", value as? String ?? "unavailable")
              exit(1)
          }
          return
        } else {
          print(error)
        }
        exit(1)
      }
    }
  }
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--pending-estimate" {
    check("""
      click('[data-page=drives]')
      await wait(()=>one('.agentJobs'))
      click('.agentJobs')
      await wait(()=>one('.pendingApprovals'))
      click('.pendingApprovals')
      await wait(()=>one('.viewCachedEstimate'))
      click('.viewCachedEstimate')
      await wait(()=>one('.cachedEstimate'))
      const text=one('dialog').innerText
      if(!text.includes(planID)||!text.includes('historical estimates')||
         !text.includes('Recovery data')||!text.includes('Index data')||
         ['undefined','synthetic/input','file.bin','mcp.save.','NaN'].some(s=>text.includes(s))||
         one('dialog input, dialog .declineRequest, dialog .approvalCommand'))
        throw Error('invalid pending estimate')
      click('.estimateBack')
      await wait(()=>one('.approvalsPage'))
      if(one('.approvalCommand')?.textContent!=='rlq approve '+planID)throw Error('request changed')
      """, arguments: ["planID": CommandLine.arguments[3]]) {
        guard observedOperations.suffix(3).elementsEqual(["approvals","approvalestimate","approvals"]) else { exit(10) }
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0 else { exit(4) }
        print("Native offline pending estimate and return to approvals passed")
        exit(0)
    }
    return
  }
  func continueReceipt(_ downloading: Process) {
    guard !downloading.isRunning, downloading.terminationStatus == 0, downloading !== host.process,
          picks == 0, observedOperations == receiptSteps else { print(observedOperations); exit(10) }
    // Leave the form open until the parent independently verifies the saved entry.
    FileHandle.standardOutput.write(Data("CHECK_RECEIPT\n".utf8))
    guard let id = readLine(), UUID(uuidString: id)?.uuidString.lowercased() == id else { exit(10) }
    exerciseOllama(id)
  }
  if starterJourney || (CommandLine.arguments.count == 9 && ["--starter-review", "--starter-save"].contains(CommandLine.arguments[2])) {
    let downloading = host.process
    let saving = starterJourney || CommandLine.arguments[2] == "--starter-save"
    let args: [String: Any]
    if qwen25 {
      guard let pin = trialImports["--ollama-qwen-import"] else { exit(10) }
      args = ["repo": "Qwen/Qwen2.5-0.5B-Instruct-GGUF",
              "revision": "9217f5db79a29953eb74d5343926648285ec7e67",
              "file": "qwen2.5-0.5b-instruct-q4_k_m.gguf", "digest": pin.digest,
              "size": pin.bytes, "total": 491416231, "saving": true, "journey": true,
              "expectedDrive": CommandLine.arguments[4]]
    } else if catalogQwen {
      guard let pin = trialImports["--ollama-qwen35-import"] else { exit(10) }
      args = ["repo": "unsloth/Qwen3.5-2B-GGUF",
              "revision": "f6d5376be1edb4d416d56da11e5397a961aca8ae",
              "file": "Qwen3.5-2B-Q4_K_M.gguf", "digest": pin.digest,
              "size": pin.bytes, "total": 1280899899, "saving": true, "journey": true,
              "expectedDrive": CommandLine.arguments[4]]
    } else if deepSeek {
      guard let pin = trialImports["--ollama-deepseek-import"] else { exit(10) }
      args = ["repo": "unsloth/DeepSeek-R1-Distill-Qwen-1.5B-GGUF",
              "revision": "3cb4d15544a2a5e07439592b9a0965b6445fbd34",
              "file": "DeepSeek-R1-Distill-Qwen-1.5B-Q4_K_M.gguf", "digest": pin.digest,
              "size": pin.bytes, "total": 1117346735, "saving": true, "journey": true,
              "expectedDrive": CommandLine.arguments[4]]
    } else {
      args = ["repo": CommandLine.arguments[3], "revision": CommandLine.arguments[4],
              "file": CommandLine.arguments[5], "digest": CommandLine.arguments[6],
              "size": CommandLine.arguments[7], "total": CommandLine.arguments[8],
              "saving": saving, "journey": false, "expectedDrive": ""]
    }
    check("""
      await wait(()=>one('[data-page=sources]'))
      click('[data-page=sources]')
      await wait(()=>one('.sourceCard'))
      const input=one('.sourceFind input')
      input.value=repo
      input.dispatchEvent(new Event('input'))
      if(document.querySelectorAll('.sourceCard').length!==1||one('.sourceCard').disabled)
        throw Error('expected one online starter')
      click('.sourceCard')
      await wait(()=>one('dialog .variant')||one('dialog .error'),1200)
      if(one('dialog .variant')?.value!==file||!one('dialog').textContent.includes(revision))
        throw Error('wrong pinned revision or variant')
      click('dialog .primary')
      await wait(()=>!one('dialog .variant')&&!one('dialog .progress')&&one('dialog .actions button'),1200)
      if(!one('dialog details details summary'))throw Error('starter review unavailable '+(one('dialog').textContent.match(/[A-Z]{2,}_[A-Z_]{3,}/)?.[0]||'no code'))
      click('dialog details summary')
      click('dialog details details summary')
      await wait(()=>one('dialog details pre'))
      const plan=JSON.parse(one('dialog details pre').textContent)
      const weights=plan.remote.selected.filter(row=>row.role==='weights')
      if(plan.input.repo!==repo||plan.remote.revision!==revision||plan.input.variant!==file||
         plan.download_bytes!==Number(total)||plan.execution!==false||weights.length!==1||
         weights[0].path!==file||weights[0].size!==Number(size)||
         weights[0].algorithm!=='sha256'||weights[0].hash!==digest)
        throw Error('starter plan differs from the tested public model')
      if(saving){
        const companions=repo==='unsloth/DeepSeek-R1-Distill-Qwen-1.5B-GGUF'?[
          ['README.md','card',24744,'739a38fd3f86b86c04444cdfce3eb8370661f109'],
          ['config.json','config',679,'68c044b63c894bc0c3d334a44bed2856d6d6815d'],
        ]:repo==='unsloth/Qwen3.5-2B-GGUF'?[
          ['README.md','card',64059,'2780db422ff7e0da439d56b040e67cd53d931222'],
        ]:repo==='Qwen/Qwen2.5-0.5B-Instruct-GGUF'?[
          ['LICENSE','licence',11343,'6634c8cc3133b3848ec74b9f275acaaa1ea618ab'],
          ['README.md','card',4856,'6c5b52e47b307cc84626fe22508f95e1cf617488'],
        ]:repo==='bartowski/SmolLM2-135M-Instruct-GGUF'?[
          ['README.md','card',10039,'21ee370e26e197f591ef3e1d288b9d91eb8ce3e7'],
        ]:null
        if(!companions||plan.remote.selected.length!==companions.length+1||!companions.every(([path,role,size,hash])=>
          plan.remote.selected.some(row=>row.path===path&&row.role===role&&row.size===size&&
            row.hash===hash&&row.algorithm==='git-blob-sha1')))
          throw Error('unexpected starter companions')
        click('dialog .primary')
        await wait(()=>one('dialog .success')&&one('.openSaved'),18000)
        click('dialog details summary')
        await wait(()=>one('dialog details pre'))
        const receipt=JSON.parse(one('dialog details pre').textContent)
        if(receipt.vault_id!==plan.vault_id||!receipt.model_id||receipt.operation_id!==plan.plan_id)
          throw Error('incorrect download receipt')
        if(journey){
          if(receipt.vault_id!==expectedDrive||!one('.savedProvider')?.getClientRects().length||
             one('.savedProvider').disabled)throw Error('missing receipt provider option')
          click('.savedProvider')
          await wait(()=>one('.providerSubmit')||one('dialog .error'),3600)
          if(!one('.providerSubmit')||one('.providerEngine').value!=='ollama'||
             one('.providerMode').value!=='copy'||one('.providerTokens').value!==''||
             one('.tile')?.dataset.id!==receipt.model_id||!one('dialog').textContent.includes(receipt.model_id)||
             !one('dialog').textContent.includes(expectedDrive)||one('.providerConfirmation,.providerCandidate,.providerLoaded'))
            throw Error('wrong saved starter or inherited consent')
          return true
        }
        click('.openSaved')
        await wait(()=>one('.inspectSaved'))
        click('.inspectSaved')
        await wait(()=>one('dialog .success')&&one('.providerCheck'),3600)
        click('dialog details summary')
        await wait(()=>one('dialog details pre'))
        const scan=JSON.parse(one('dialog details pre').textContent)
        if(!scan.intact||!scan.integrity_matches||scan.model.id!==receipt.model_id||
          scan.vault_id!==plan.vault_id||!scan.model.confirmed)
          throw Error('saved starter inspection failed')
      } else {
        click('dialog .actions button')
        await wait(()=>!one('dialog[open]'))
      }
      """, arguments: args) {
        if starterJourney {
          continueReceipt(downloading)
          return
        }
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let expected = ["list","repository","hub"] + (saving ? ["approve","list","inspect"] : ["cancel"])
        guard host.process.terminationStatus == 0, observedOperations == expected
        else { print(observedOperations); exit(10) }
        print(saving ? "Verified saved starter and inspection" : "Verified pinned starter preview and cancellation", CommandLine.arguments[3])
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--fit-notice" {
    let first = CommandLine.arguments[3] == "first"
    check("""
      await wait(()=>one('.tile'))
      if(document.querySelectorAll('.tile').length!==1)throw Error('expected grouped copies')
      click('[data-page=drives]')
      await wait(()=>one('.manageDrive'))
      click('.manageDrive')
      click('.fitSettings')
      if(!!one('.clearFit')===first)throw Error('wrong prior memory fit state')
      click('.rememberFit')
      await wait(()=>one('.fitConfirm'))
      click('.fitConfirm')
      await wait(()=>one('.fitReceipt'))
      const rows=document.querySelectorAll('.fitReceipt .fitNewModel')
      const empty=one('.fitReceipt').textContent.includes('No newly fitting models')
      if(first){
        if(empty||rows.length!==1||!rows[0].textContent.includes('sample')||
          !rows[0].textContent.includes(modelID)||one('.fitReceipt').textContent.includes(archiveID)||
          document.querySelectorAll('.fitRunCheck').length!==1)
          throw Error('expected only the eligible chat copy')
        click('.fitRunCheck')
        await wait(()=>one('.runSubmit'))
        const text=one('dialog').textContent
        if(!text.includes(modelID)||text.includes(archiveID)||one('.runKey').value||
          one('.runTokens').value||one('.runVersion').value||one('.runResults'))
          throw Error('wrong or prefilled readiness form')
        click('.runSubmit')
        await wait(()=>one('.runStatus'))
        if(!one('.runResults').textContent.includes(modelID)||
          one('.runStatus').textContent!=='No runtime has been verified for this model.'||
          one('.reviewVaultChat'))throw Error('unexpected readiness result')
        click('.runProvider')
        await wait(()=>one('.providerSubmit'))
        if(!one('.providerTokens').value||!one('dialog').textContent.includes(modelID)||
          one('dialog').textContent.includes(archiveID))throw Error('readiness selection lost')
        one('.providerTokens').value=''
        click('.providerSubmit')
        await wait(()=>one('.providerResults'))
        if(!one('.providerResults').textContent.includes(modelID)||one('.ollamaImport')||
          one('.providerLoaded')||one('.ollamaChat')||one('.ollamaMemoryManage'))
          throw Error('offline estimate granted an online action')
      }else if(!empty||rows.length||one('.fitRunCheck')||one('.runSubmit')){
        throw Error('repeated fit notice on the same computer')
      }
      """, arguments: ["first": first, "modelID": CommandLine.arguments[4],
                        "archiveID": CommandLine.arguments[5]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let expected = ["list", "rememberfit", "approve"] + (first ? ["list", "runcheck", "providercheck"] : [])
        guard host.process.terminationStatus == 0, observedOperations == expected
        else { print(observedOperations); exit(10) }
        print("Offline memory fit notice and explicit readiness check passed", CommandLine.arguments[3])
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--archive-copy" {
    let env = ProcessInfo.processInfo.environment
    guard dir.lastPathComponent.hasPrefix("duplicate-copy-test-"), env["HOME"] == dir.path,
      env["RELIQUARY_HOME"] == dir.appendingPathComponent("local").path,
      env["RELIQUARY_OFFLINE"] == "1"
    else { exit(21) }
    check("""
      await wait(()=>one('.tile'))
      const search=one('input[type=search]')
      search.value=archive
      search.dispatchEvent(new Event('input'))
      if(one('.tile')?.dataset.id!==archive)throw Error('wrong original')
      click('.tile .cover')
      click('.runCheck')
      one('.runTokens').value='512'
      one('.runRuntimeOptions').open=true
      one('.runKey').value=publicKey
      one('.runVersion').value='v1.2.3'
      click('.runSubmit')
      await wait(()=>one('.runResults'))
      const choice=one('.runChatCopy')
      if(one('.runStatus').textContent!=='Saved for preservation only.'||one('.runProvider')||
        !one('.runResults').textContent.includes(archive)||document.querySelectorAll('.runChatCopy').length!==1||
        !choice.textContent.includes(ready)||choice.textContent.includes(archive))
        throw Error('archive did not offer the exact chat copy')
      choice.click()
      await wait(()=>one('.runSubmit'))
      if(!one('dialog').textContent.includes(ready)||one('dialog').textContent.includes(archive)||
        one('.runTokens').value!=='512'||one('.runKey').value||one('.runVersion').value||
        one('.runRuntimeOptions').open||one('.runResults,.providerSubmit,.reviewVaultChat'))
        throw Error('expected fresh readiness form with context only')
      const form=one('.runSubmit')
      choice.click()
      if(!form.isConnected)throw Error('detached copy action remained usable')
      click('.runSubmit')
      await wait(()=>one('.runResults'))
      if(!one('.runResults').textContent.includes(ready)||one('.runResults').textContent.includes(archive)||
        one('.runChatCopy,.reviewVaultChat')||!one('.runProvider'))
        throw Error('wrong chat readiness result')
      click('dialog > .actions button:first-child')
      if(one('dialog[open]')||one('.tile')?.dataset.id!==archive||search.value!==archive)
        throw Error('archive selection lost')
      """, arguments: ["archive": CommandLine.arguments[3], "ready": CommandLine.arguments[4],
        "publicKey": CommandLine.arguments[5]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 0,
          observedOperations == ["list", "runcheck", "runcheck"]
        else { print(observedOperations); exit(10) }
        print("Native archive to independent chat copy check passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--duplicate-copy" {
    let env = ProcessInfo.processInfo.environment
    guard dir.lastPathComponent.hasPrefix("duplicate-copy-test-"), env["HOME"] == dir.path,
      env["RELIQUARY_HOME"] == dir.appendingPathComponent("local").path,
      env["RELIQUARY_OFFLINE"] == "1"
    else { exit(21) }
    check("""
      await wait(()=>one('.tile')&&one('.filters'))
      const tileFor=id=>{
        if(document.querySelectorAll('.tile').length!==1||one('.tile').dataset.id!==id)
          throw Error('wrong representative')
      }
      const chooseHealth=value=>{
        click('.filters')
        const health=one('.filterField option[value=recent]').parentElement
        health.value=value
        health.dispatchEvent(new Event('change'))
        if(!one('dialog .primary').textContent.includes('(1)'))throw Error('copy count')
        click('dialog .primary')
      }
      const searchFor=value=>{
        const field=one('input[type=search]')
        field.value=value
        field.dispatchEvent(new Event('input'))
      }
      const detailsFor=(id,other,label)=>{
        if(!one('dialog[open] .identity')?.textContent.includes(id)||
           !one('dialog .switchCopy')?.textContent.includes(other)||
           !one('dialog').innerText.includes(label))throw Error('wrong copy details')
      }
      tileFor(changed)
      chooseHealth('recent')
      tileFor(recent)
      searchFor(changed)
      if(one('.tile')||!one('.empty'))throw Error('substituted matching sibling')
      searchFor(recent)
      tileFor(recent)
      click('.tile .cover')
      detailsFor(recent,changed,'Recent check')
      const previous=one('dialog .switchCopy')
      previous.click()
      detailsFor(changed,recent,'Files changed')
      click('dialog .switchCopy')
      detailsFor(recent,changed,'Recent check')
      previous.click()
      detailsFor(recent,changed,'Recent check')
      click('dialog .actions button')
      searchFor('')
      chooseHealth('attention')
      tileFor(changed)
      click('.tile .cover')
      detailsFor(changed,recent,'Files changed')
      click('dialog .switchCopy')
      detailsFor(recent,changed,'Recent check')
      click('.inspectSaved')
      await wait(()=>one('dialog .success'))
      if(!one('dialog').innerText.includes(recent)||one('.recoverModel'))
        throw Error('inspection targeted wrong copy')
      """, arguments: ["changed": CommandLine.arguments[3], "recent": CommandLine.arguments[4]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, observedOperations == ["list", "inspect"]
        else { print(observedOperations); exit(10) }
        print("Native duplicate-copy filters, switching and inspection passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--saved-chats" {
    let env = ProcessInfo.processInfo.environment
    let profile = dir.appendingPathComponent("local")
    let history = profile.appendingPathComponent("chat-history")
    let target = "019246fc-8dd0-7a40-8c0e-b878580cd080"
    let sibling = "019246fc-8dd0-7a40-8c0e-b878580cd081"
    let digest = CommandLine.arguments[3]
    guard dir.lastPathComponent.hasPrefix("saved-chats-test-"), env["HOME"] == dir.path else { exit(21) }
    guard env["RELIQUARY_OFFLINE"] == "1", env["RELIQUARY_HOME"] == profile.path else { exit(22) }
    // Foundation can normalize /private/var to /var. Resolve the root too,
    // then require both directories beneath it to be the actual named ones.
    let expected = dir.resolvingSymlinksInPath().appendingPathComponent("local/chat-history")
    guard history.resolvingSymlinksInPath().path == expected.path else { exit(23) }
    guard let bytes = try? Data(contentsOf: history.appendingPathComponent("chat-\(target).json")),
      bytes == Data(#"{"version":1,"turns":[["private-question-0","private-answer"]]}"#.utf8),
      SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == digest
    else { exit(24) }
    let file = history.appendingPathComponent("chat-\(target).json")
    let partial = "019246fc-8dd0-7a40-8c0e-b878580cd079"
    let partialDigest = SHA256.hash(data: Data("private-interrupted".utf8))
      .map { String(format: "%02x", $0) }.joined()
    func replaceChat() {
      do {
        try bytes.write(to: file, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
      } catch { exit(26) }
    }
    // Deterministically substitute the file after the native pipe closes,
    // before the Finder handoff, retaining both the SHA-256 and permissions.
    let fields = ["chat": target, "digest": digest]
    guard let helper = host.process.executableURL,
      let location = ChatLocation(["op": "chatlocation", "chat": target, "digest": digest]),
      let data = ReportLocation.readLocation(helper, argument: "--chat-location", fields: fields),
      let record = try? JSONSerialization.jsonObject(with: data) as? [String: String],
      let binding = record["binding"], location.validatedPath(data, binding: binding) == file.path
    else { exit(28) }
    for key in ["profile", "history", "file", "size", "modified", "changed"] {
      var altered = record
      altered[key] = "0"
      guard let changed = try? JSONSerialization.data(withJSONObject: altered),
        location.validatedPath(changed, binding: binding) == nil else { exit(29) }
    }
    replaceChat()
    guard location.validatedPath(data, binding: binding) == nil else { exit(30) }
    var prompts = 0, selections = 0
    host.confirmChatLocation = { id in
      guard id == target else { exit(25) }
      prompts += 1
      if prompts == 3 {
        // Same name, digest and permissions, new inode during consent.
        replaceChat()
      }
      return prompts != 1
    }
    host.selectChatFile = { path in
      guard prompts == 2, selections == 0, path == file.path else { exit(27) }
      selections += 1
    }
    check("""
      const privateCheck=()=>{
        if(['private-question','private-answer','private-interrupted','saved-chats-test-'].some(v=>one('dialog').textContent.includes(v)))
          throw Error('private chat content exposed')
      }
      const rows=()=>Array.from(document.querySelectorAll('.savedChat'))
      await wait(()=>one('[data-page=drives]'))
      click('[data-page=drives]')
      await wait(()=>one('.localData'))
      for(const cancel of [true,false]){
        click('.localData')
        click('.reviewSavedChats')
        await wait(()=>rows().length===3)
        privateCheck()
        if(!rows()[0].textContent.includes(sibling)||!rows()[1].textContent.includes(target)||
          !rows()[2].textContent.includes(partial)||rows()[2].querySelector('.revealSavedChat'))
          throw Error('wrong chat list')
        if(cancel){
          const request=fields=>window.webkit.messageHandlers.library.postMessage({
            op:'chatlocation',chat:target,digest,...fields
          })
          const injected=await request({path:'/forged'})
          if(injected.error!=='INVALID_INPUT')throw Error('accepted path')
          const reveal=rows()[1].querySelector('.revealSavedChat')
          for(const status of ['.reportRevealCancelled','.chatRevealed']){
            reveal.click()
            await wait(()=>one(status)?.textContent&&!reveal.disabled)
            privateCheck()
          }
          for(const fields of [{},{chat:partial,digest:partialDigest},{digest:'0'.repeat(64)}]){
            const failed=await request(fields)
            if(failed.error!=='CHECK_INCOMPLETE'||Object.keys(failed).length!==1)
              throw Error('accepted changed or interrupted chat')
          }
        }
        rows()[1].querySelector('.reviewRemoveChat').click()
        await wait(()=>one('.removeChatReview'))
        privateCheck()
        const review=one('.removeChatReview').textContent
        const apply=one('.confirmRemoveChat'), input=one('.removeChatID')
        if(!review.includes(target)||!review.includes(digest)||review.includes(sibling)||
          input.value||!apply.disabled||document.activeElement!==one('.cancelRemoveChat'))
          throw Error('incorrect deletion review')
        for(const value of [sibling,target+' ',target]){
          input.value=value
          input.dispatchEvent(new Event('input'))
          if(apply.disabled!==(value!==target))throw Error('chat confirmation mismatch')
        }
        if(cancel){
          click('.cancelRemoveChat')
          await wait(()=>!one('dialog[open]'))
        }else apply.click()
      }
      await wait(()=>one('.removedChat'))
      privateCheck()
      if(!one('dialog').textContent.includes(target))throw Error('wrong receipt')
      click('.reviewSavedChats')
      await wait(()=>rows().length===2)
      privateCheck()
      if(!rows()[0].textContent.includes(sibling)||one('dialog').textContent.includes(target))
        throw Error('wrong remaining chat')
      """, arguments: ["target": target, "sibling": sibling, "digest": digest,
                        "partial": partial, "partialDigest": partialDigest]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, prompts == 3, selections == 1,
          observedOperations == ["list", "savedchats", "chatlocation", "chatlocation",
            "chatlocation", "chatlocation", "chatlocation", "removechat", "cancel",
            "savedchats", "removechat", "approve", "savedchats"]
        else { print(observedOperations); exit(10) }
        print("Native saved chat removal passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--reports" {
    let environment = ProcessInfo.processInfo.environment
    let root = dir.resolvingSymlinksInPath().path
    guard environment["RELIQUARY_OFFLINE"] == "1", let home = environment["RELIQUARY_HOME"],
      root != "/", URL(fileURLWithPath: home).resolvingSymlinksInPath().path.hasPrefix(root + "/"),
      CommandLine.arguments[3].range(of: "\\A[a-f0-9]{64}\\z", options: .regularExpression) != nil
    else { exit(10) }
    guard let entries = try? FileManager.default.contentsOfDirectory(atPath: home),
      let name = entries.first(where: { $0.hasPrefix("comparison-") && !$0.hasSuffix(".receipt") }),
      UUID(uuidString: String(name.dropFirst("comparison-".count))) != nil
    else { exit(10) }
    let ticket = ["op": "reportlocation", "id": CommandLine.arguments[3], "state": "saved"]
    guard let location = ReportLocation(ticket) else { exit(10) }
    let expected = home + "/" + name
    func validate(_ changes: [String: String]) -> String? {
      var record = location.fields
      record["path"] = expected
      record.merge(changes) { _, new in new }
      guard let data = try? JSONSerialization.data(withJSONObject: record) else { exit(10) }
      return location.validatedPath(data, environment: environment)
    }
    guard validate([:]) == expected, validate(["extra": ""]) == nil,
      validate(["id": String(repeating: "0", count: 64)]) == nil,
      validate(["state": "trashed"]) == nil, validate(["path": home + "/./" + name]) == nil,
      validate(["path": expected + "/report.json"]) == nil
    else { exit(10) }
    var prompts = [String]()
    var selections = [String]()
    host.confirmReportLocation = { id, state in
      guard id == CommandLine.arguments[3] else { exit(10) }
      prompts.append(state)
      return prompts.count.isMultiple(of: 2)
    }
    host.selectReportFolder = { path in
      guard prompts.count == 2 * (selections.count + 1),
        let state = prompts.last,
        path == home + "/" + (state == "saved" ? name : ".trash-" + name),
        FileManager.default.fileExists(atPath: path + "/report.json")
      else { exit(10) }
      selections.append(state)
    }
    check("""
      click('[data-page=drives]')
      if(one('.manageDrive'))throw Error('expected a disposable profile without a vault')
      const privateView=()=>{
        const text=one('dialog').textContent
        if(!text.includes(reportID)||['reports-test-','private-sentinel','answer-sentinel','comparison-',
          'report.html','report.json'].some(value=>text.includes(value)))
          throw Error('report identity or privacy mismatch')
      }
      for(const key of ['path','folder','file']){
        const reply=await window.webkit.messageHandlers.library.postMessage({
          op:'reportlocation',id:reportID,state:'saved',[key]:'/forged'
        }).catch(error=>{
          if(!String(error).includes('INVALID_INPUT'))throw error
          return {error:'INVALID_INPUT'}
        })
        if(reply.error!=='INVALID_INPUT')throw Error('report path injection')
      }
      click('.comparisonReports')
      for(const step of ['cancel','trash','restore','trash','purge']){
        await wait(()=>one('.reportRow'))
        privateView()
        const saved=step==='trash'||step==='cancel'
        if(document.querySelectorAll('.reportRow').length!==1||
          one('.reportState').textContent!==(saved?'Saved':'In trash')||
          !!one('.reportTrash')!==saved||!!one('.reportRestore')===saved||!!one('.reportPurge')===saved||
          !one('.reportReveal'))
          throw Error('invalid report actions')
        if(step==='cancel'||step==='restore'){
          const reveal=one('.reportReveal')
          for(const status of ['.reportRevealCancelled','.reportRevealed']){
            reveal.click()
            await wait(()=>one(status)?.textContent&& !reveal.disabled)
            if(!reveal.isConnected||document.activeElement!==reveal)throw Error('lost report focus')
            privateView()
          }
        }
        click('.reportLocate summary')
        if(one('.reportLocate pre').textContent!=='rlq reports locate '+reportID)
          throw Error('incorrect terminal instruction')
        click(saved?'.reportTrash':step==='restore'?'.reportRestore':'.reportPurge')
        await wait(()=>one('.reportReview'))
        privateView()
        if(document.activeElement!==one('.cancelReport'))throw Error('unsafe default report action')
        if(step==='cancel'){
          click('.cancelReport')
          continue
        }
        const approve=one('.approveReport')
        if(step==='purge'){
          const typed=one('.reportConfirmation')
          const expected='PURGE '+reportID
          if(!approve.disabled||typed.value||!approve.classList.contains('danger')||
            !one('.reportReview').textContent.includes('cannot be undone')||
            !one('.reportReview').textContent.includes(expected))throw Error('unsafe purge review')
          for(const phrase of [reportID,'TRASH '+reportID,expected+' ',expected]){
            typed.value=phrase
            typed.dispatchEvent(new Event('input'))
            if(approve.disabled===(phrase===expected))throw Error('incorrect report confirmation check')
          }
        }else if(approve.disabled||one('.reportConfirmation'))throw Error('wrong reversible action')
        approve.click()
        await wait(()=>one('.reportDone'))
        privateView()
        click('.reportList')
      }
      await wait(()=>one('.reportEmpty'))
      if(one('.reportRow')||one('dialog').textContent.includes(reportID))throw Error('report still listed')
      """, arguments: ["reportID": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let reveal = ["reportlocation", "reportlocation"]
        let change = ["reportreview", "reportapply", "reports"]
        var expected = ["list", "reports"] + reveal + ["reportreview", "cancel", "reports"]
        expected += change + reveal + change + change + change
        guard host.process.terminationStatus == 0, observedOperations == expected,
          prompts == ["saved", "saved", "trashed", "trashed"], selections == ["saved", "trashed"]
        else { print(observedOperations); exit(10) }
        print("Native comparison report privacy, trash, restore and permanent deletion passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--smolvlm-editions" {
    let original = host.process
    check("""
      click('[data-page=sources]')
      await wait(()=>one('.compareEditions[data-alias=smolvlm]'))
      click('.compareEditions[data-alias=smolvlm]')
      click('.loadEditions')
      await wait(()=>one('.editionChoice[data-variant=both]'),2400)
      if(!one('.editionChoice[data-variant=images]'))throw Error('missing projector option')
      click('.editionChoice[data-variant=both]')
      await wait(()=>one('.approveFamily'),2400)
      const review=[...document.querySelectorAll('dialog details')].at(-1)
      review.querySelector('summary').click()
      await wait(()=>review.querySelector('pre'))
      const plan=JSON.parse(review.querySelector('pre').textContent)
      const [chat,original]=plan.pack_items
      const expected=['72e986006ef53e37cdd3f6d4241c90b0f01df376','753c1752602b5e739af7a7fa6947a635051897a3']
      if(plan.vault_id!==drive||plan.execution!==false||plan.disclosure!==false||
         plan.input.action!=='family'||plan.input.alias!=='smolvlm'||plan.input.variant!=='both'||
         plan.download_bytes!==1456700928||plan.pack_items.length!==2||
         !plan.pack_items.every((m,i)=>m.revision===expected[i]&&!m.reuse&&m.selected.every(f=>f.role!=='projector'))||
         chat.selected.find(f=>f.role==='weights')?.hash!=='9d4612de6a42214499e301494a3ecc2be0abdd9de44e663bda63f1152fad1bf4'||
         original.selected.find(f=>f.role==='weights'&&f.path==='model.safetensors')?.hash!==
           'd05b567eeaf534e83d375551f068ed57b5f52d37c657197f644af5ef9db091a2')
        throw Error('unrecognized editions')
      click('.approveFamily')
      await wait(()=>document.querySelectorAll('.savedFamilyEntry').length===2||one('dialog .error'),30000)
      const entries=document.querySelectorAll('.savedFamilyEntry')
      if(entries.length!==2||!entries[0].querySelector('.savedProvider')||entries[1].querySelector('.savedProvider'))
        throw Error('missing independent receipt options')
      click('dialog details summary')
      await wait(()=>one('dialog details pre'))
      const receipt=JSON.parse(one('dialog details pre').textContent)
      if(receipt.operation_id!==plan.plan_id||receipt.vault_id!==drive||new Set(receipt.model_ids).size!==2)
        throw Error('unverified receipt')
      entries[1].querySelector('.openSaved').click()
      await wait(()=>one('.inspectSaved'),3600)
      if(!one('.identity').textContent.includes(receipt.model_ids[1]))throw Error('wrong original')
      """, arguments:["drive":CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard !original.isRunning, original.terminationStatus == 0, original !== host.process,
          host.process.terminationStatus == 0, picks == 0,
          observedOperations == ["list","familyinfo","reviewfamily","approve","list"]
        else { exit(10) }
        print("SmolVLM editions stored and publisher original opened")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 3, CommandLine.arguments[2] == "--family-preview" {
    check("""
      click('[data-page=sources]')
      await wait(()=>one('.compareEditions[data-alias=qwen]'))
      click('.compareEditions[data-alias=qwen]')
      await wait(()=>one('.loadEditions'))
      click('.loadEditions')
      await wait(()=>one('.editionChoice[data-variant=both]'))
      if(document.querySelectorAll('.editionChoice:disabled').length!==3 ||
          one('.editionChoice:enabled,.approveFamily') || !one('dialog .actions .primary'))
        throw Error('missing destination guard')
      """) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard observedOperations == ["list","familyinfo"], picks == 0,
          host.process.terminationStatus == 0 else { exit(10) }
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--family-receipts" {
    let original = host.process
    let drive = CommandLine.arguments[3]
    let revisions = Array(CommandLine.arguments[4...5])
    func checkpoint(_ name: String) {
      FileHandle.standardOutput.write(Data((name + "\n").utf8))
      guard readLine() == "continue" else { exit(10) }
    }
    check("""
      click('[data-page=sources]')
      await wait(()=>one('.compareEditions[data-alias=qwen]'))
      if(document.querySelectorAll('.sourceCard').length!==8||
        !one('.compareEditions[data-alias=smolvlm]'))throw Error('missing edition comparison')
      click('.compareEditions[data-alias=qwen]')
      await wait(()=>one('.loadEditions'))
      if(one('.editionChoice,.approveFamily'))throw Error('edition choices before consent')
      """) {
      guard observedOperations == ["list"] else { exit(10) }
      checkpoint("LOCAL")
      check("""
        click('.loadEditions')
        await wait(()=>one('.editionChoice[data-variant=both]'))
        const pinned=()=>revisions.every(rev=>one('dialog').textContent.includes(rev))
        if(!pinned()||!one('.editionChoice[data-variant=chat]')||
           !one('.editionChoice[data-variant=original]')||one('.editionChoice[data-variant=images]'))
          throw Error('incorrect pinned edition choices')
        click('.editionChoice[data-variant=both]')
        await wait(()=>one('.approveFamily'))
        if(!pinned()||!one('.cancelFamily'))throw Error('missing review for both editions')
        click('.cancelFamily')
        await wait(()=>!one('dialog[open]'))
        click('.compareEditions[data-alias=qwen]')
        await wait(()=>one('.loadEditions'))
        click('.loadEditions')
        await wait(()=>one('.editionChoice[data-variant=both]'))
        click('.editionChoice[data-variant=both]')
        await wait(()=>one('.approveFamily'))
        if(!pinned())throw Error('fresh review lost pins')
        """, arguments: ["revisions": revisions]) {
        checkpoint("REVIEW")
        check("""
          const openEdition=async index=>{
            click('.approveFamily')
            await wait(()=>document.querySelectorAll('.savedFamilyEntry').length===2)
            const entries=[...document.querySelectorAll('.savedFamilyEntry')]
            click('dialog details summary')
            await wait(()=>one('dialog details pre'))
            const receipt=JSON.parse(one('dialog details pre').textContent)
            const ids=receipt.model_ids
            if(receipt.vault_id!==drive||ids.length!==2||ids[0]===ids[1]||
              !entries.every((entry,i)=>entry.textContent.includes(ids[i])&&entry.querySelector('.openSaved')))
              throw Error('wrong family receipt')
            entries[index].querySelector('.openSaved').click()
            await wait(()=>one('.inspectSaved'))
            const text=one('.identity').textContent
            if(!text.includes(drive)||!text.includes(ids[index])||text.includes(ids[1-index])||
              document.querySelectorAll('.tile').length!==2)throw Error('wrong edition opened')
            return ids
          }
          const first=await openEdition(0)
          click('dialog .actions button')
          await wait(()=>!one('dialog[open]'))
          click('[data-page=sources]')
          click('.compareEditions[data-alias=qwen]')
          await wait(()=>one('.loadEditions'))
          click('.loadEditions')
          await wait(()=>one('.editionChoice[data-variant=both]'))
          click('.editionChoice[data-variant=both]')
          await wait(()=>one('.approveFamily'))
          const next=await openEdition(1)
          if(!first.every((id,i)=>id===next[i]))throw Error('edition reuse changed identities')
          """, arguments: ["drive": drive]) {
          try? host.input.fileHandleForWriting.close()
          host.process.waitUntilExit()
          let review = ["familyinfo", "reviewfamily"]
          let save = review + ["approve", "list"]
          let expected = ["list"] + review + ["cancel"] + save + save
          guard !original.isRunning, original.terminationStatus == 0, original !== host.process,
            host.process.terminationStatus == 0, picks == 0, observedOperations == expected
          else { print(observedOperations); exit(10) }
          print("Native family comparison, cancellation, reuse and independent details passed")
          exit(0)
        }
      }
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--pack-receipts" {
    let original = host.process
    var selections = 0
    host.pickPack = {
      selections += 1
      guard selections <= 2 else { exit(10) }
      return dir.appendingPathComponent("two.toml").path
    }
    check("""
      await wait(()=>one('.tile'))
      const pack=async(reused)=>{
        click('[data-page=sources]')
        click('.starterPacks')
        click('.openPack')
        await wait(()=>one('.reviewPack'))
        if(document.querySelectorAll('.packEntry').length!==2)throw Error('missing pack entry')
        click('.reviewPack')
        await wait(()=>one('.approvePack'))
        if(one('.approvePack').innerText.includes('Reuse on Travel')!==reused)
          throw Error('wrong reuse review')
        click('.approvePack')
        await wait(()=>one('.savedPackEntry')&&one('.savedRuntimes'))
        const [archive,chat,extra]=document.querySelectorAll('.savedPackEntry')
        if(!chat||extra||!archive.querySelector('.openSaved')||archive.querySelector('.savedProvider')||
          !chat.querySelector('.openSaved')||!chat.querySelector('.savedProvider'))
          throw Error('incorrect per-entry controls')
        click('dialog details summary')
        await wait(()=>one('dialog details pre'))
        const receipt=JSON.parse(one('dialog details pre').textContent)
        const [id,next]=receipt.model_ids
        if(id!==first||!next||next===id||drive!==receipt.vault_id||
          !archive.textContent.includes(first)||!chat.textContent.includes(next))
          throw Error('wrong receipt identity')
        return {archive,chat,next}
      }
      const mixed=await pack(false)
      mixed.archive.querySelector('.openSaved').click()
      await wait(()=>one('.inspectSaved'))
      const exact=(node,id,other)=>node.textContent.includes(id)&&node.textContent.includes(drive)&&
        !node.textContent.includes(other)
      if(!exact(one('.identity'),first,mixed.next))throw Error('wrong archive details')
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      const again=await pack(true)
      if(again.next!==mixed.next)throw Error('second save duplicated a model')
      mixed.chat.querySelector('.savedProvider').click()
      again.chat.querySelector('.savedProvider').click()
      await wait(()=>one('.providerSubmit'))
      if(!exact(one('dialog'),again.next,first)||one('.providerResults')||
         document.querySelectorAll('.tile').length!==2)throw Error('wrong provider form')
      """, arguments: ["drive": CommandLine.arguments[3], "first": CommandLine.arguments[4]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let steps = ["openpack", "reviewpack", "approve", "list"]
        guard !original.isRunning, original.terminationStatus == 0, original !== host.process,
          host.process.terminationStatus == 0, selections == 2, picks == 0,
          observedOperations == ["list"] + steps + steps
        else { print(observedOperations); exit(10) }
        print("Native mixed and reused pack receipts opened exact details and provider form")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--source-refresh" {
    let old = host.process
    let offline = ProcessInfo.processInfo.environment["RELIQUARY_OFFLINE"] == "1"
    let probe = dir.appendingPathComponent("worker-stamp")
    do {
      // Inert files only. A same-size replacement must not pass a cached URL check.
      let bytes = Data("fixture".utf8)
      try bytes.write(to: probe, options: .withoutOverwriting)
      let stamp = try GalleryWorkerIdentity(probe)
      try bytes.write(to: probe, options: .atomic)
      let newer = try GalleryWorkerIdentity(probe)
      guard stamp != newer else { exit(10) }
      try Data("changed data".utf8).write(to: probe)
      guard try GalleryWorkerIdentity(probe) != newer else { exit(10) }
      try FileManager.default.removeItem(at: probe)
      try FileManager.default.createSymbolicLink(at: probe, withDestinationURL: dir.appendingPathComponent("ca.pem"))
      guard (try? GalleryWorkerIdentity(probe)) == nil else { exit(10) }
      try FileManager.default.removeItem(at: probe)
    } catch { exit(10) }
    var attempts = 0
    host.pick = {
      attempts += 1
      guard attempts == 1, host.process !== old, !old.isRunning, old.terminationStatus == 0 else { exit(10) }
      return nil
    }
    check("""
      await wait(()=>one('.tile'))
      const post=fields=>window.webkit.messageHandlers.library.postMessage({op:'list',...fields})
      for(const fields of [{fresh:'1',drive:'bad'},{fresh:'0'},{fresh:'1',extra:'unexpected'},
        ...(offline?[{fresh:'1',drive}]:[])]){
        if((await post(fields)).error!=='INVALID_INPUT')throw Error('accepted invalid refresh')
      }
      const current=(await post({drive})).result
      if(current?.offline!==offline||current.collection.id!==drive)throw Error('lost worker on invalid refresh')
      click('[data-page=sources]')
      const filter=one('.sourceFind input')
      for(const query of ['Qwen 3.5','Qwen3.5','unsloth/Qwen3.5-2B-GGUF','Qwen3.5-2B-Q4_K_M.gguf','qwen-3.5 Q4KM']){
        filter.value=query
        filter.dispatchEvent(new Event('input'))
        const cards=document.querySelectorAll('.sourceCard')
        if(cards.length!==1||cards[0].disabled!==offline||
           !['Qwen 3.5','2B · Q4_K_M · GGUF','unsloth'].every(text=>cards[0].textContent.includes(text)))
          throw Error('wrong local Qwen selection')
      }
      if(!offline){
        click('.sourceChanges')
        await wait(()=>one('.checkSources'))
        click('.checkSources')
        await wait(()=>one('.approveSources'))
        click('.approveSources')
        await wait(()=>one('.sourceObservation'))
        click('dialog .actions button')
        await wait(()=>!one('dialog[open]'))
        click('[data-page=models]')
        window.smokeEstimate(model)
        click('.ollamaImport')
        await wait(()=>one('.providerTokens'))
        if(one('.providerTokens').value!=='512'||!one('dialog').textContent.includes(model)||
           one('dialog .progress,.ollamaReview'))throw Error('cancel left stale import controls')
      }
      """, arguments: ["offline":offline, "drive":CommandLine.arguments[3], "model":CommandLine.arguments[4]]) {
        let expected = ["list","list"] + (offline ? [] : [
          "sourcehistory","sourcealerts","checksources","approve","list","ollamafolder"])
        guard host.process.isRunning, attempts == (offline ? 0 : 1), observedOperations == expected,
          (host.process === old) == offline else { print(observedOperations); exit(10) }
        host.process.terminate()
        host.process.waitUntilExit()
        check("""
          await window.smokeRefresh()
          if(!one('dialog .workerStopped')||one('dialog .progress')||
             document.querySelectorAll('dialog .actions button').length!==1)throw Error('dead worker retry')
          """) {
          guard observedOperations == expected else { exit(10) }
          exit(0)
        }
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--drill-export" {
    let drillScenario = """
      await wait(()=>one('.tile'))
      click('[data-page=drives]')
      // Keep the exact promise returned by the native bridge reachable until
      // WebKit delivers the rejection. Never retry a report operation.
      const refuse=async fields=>{
        if(window.pendingDrillReply)throw Error('overlapping drill reviews')
        window.pendingDrillReply=window.webkit.messageHandlers.library.postMessage(fields)
        let reply
        try {
          reply=await window.pendingDrillReply
        }catch(error){
          if(!String(error).includes('INVALID_INPUT'))throw error
          return
        }finally{
          delete window.pendingDrillReply
        }
        if(reply.error!=='INVALID_INPUT')throw Error('unexpected report grant')
      }
      for(const extra of [{folder:other},{Folder:other},{destination:other},{external:other},
        {external:'false'},{external:'true',path:other},{external:'true',unknown:'x'}])
        await refuse({op:'drillexport',...extra})
      await refuse({op:'drillsave',hash:'f'.repeat(64),destination:other})
      for(const action of ['cancel','vault','external']){
        click('.manageDrive')
        click('.drill')
        click('dialog .primary')
        await wait(()=>one('.drillSaveVault'))
        if(!one('.drillRow')||one('.approveDrillSave'))throw Error('expected read-only results')
        if(action==='cancel'){
          const before=one('.drillSaveFolder')
          before.click()
          await wait(()=>!before.isConnected&&one('.drillSaveFolder'))
          if(one('.approveDrillSave'))throw Error('picker dismissal created review')
        }
        const target=action==='vault'?vault:other
        click(action==='vault'?'.drillSaveVault':'.drillSaveFolder')
        await wait(()=>one('.drillExportReview'))
        const review=one('.drillExportReview').textContent
        for(const fact of [target+'/drill-','report.json','report.txt','model IDs'])
          if(!review.includes(fact))throw Error('missing report disclosure')
        // A background WebKit window can have an active button without
        // matching :focus. Never move focus from the test itself.
        const cancel=one('.cancelDrillSave')
        if(!cancel||cancel.disabled||document.activeElement!==cancel||
           (document.hasFocus()&&!cancel.matches(':focus')))throw Error('unsafe report default')
        if(action==='cancel') click('.cancelDrillSave')
        else {
          click('.approveDrillSave')
          await wait(()=>one('.drillSaved'))
          if(!one('.drillSaved').textContent.includes(target+'/drill-'))throw Error('wrong receipt')
          click('.drillRevisit')
          if(!one('.drillNext')||one('.drillSaveVault')||one('.drillSaveFolder'))
            throw Error('unexpected saved snapshot controls')
          click('dialog .actions button')
        }
        await wait(()=>!one('dialog[open]'))
      }
      """
    // The scenario belongs to the page. Never keep a WebKit completion handler
    // across bridge requests or replay an operation when checking progress.
    let deadline = DispatchTime.now() + 80
    DispatchQueue.main.asyncAfter(deadline: deadline) {
      print("Native drill scenario timed out")
      exit(10)
    }
    func pollDrill() {
      web.evaluateJavaScript("window.drillScenarioState") { value, error in
        guard error == nil, let state = value as? String, DispatchTime.now() < deadline
        else { print("Drill status unavailable"); exit(10) }
        if state == "pending" {
          DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { pollDrill() }
          return
        }
        guard state == "passed" else { print("Native drill scenario failed"); exit(10) }
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard picks == 3, host.process.terminationStatus == 0,
          observedOperations == ["list", "drill", "drillexport", "cancel",
                                 "drill", "drillexport", "drillsave", "drill", "drillexport", "drillsave"]
        else { print(observedOperations); exit(10) }
        print("Native drill review, cancellation and both report destinations passed")
        exit(0)
      }
    }
    // The initial about:blank can outlive a fixed startup delay on Intel CI.
    // Poll only for readiness. Once attached to the loaded page, start exactly
    // once and retain even the first await without a Swift promise callback.
    let readyBy = DispatchTime.now() + 25
    guard let paths = try? JSONSerialization.data(withJSONObject: Array(CommandLine.arguments.suffix(2))),
      let arguments = String(data: paths, encoding: .utf8)
    else { exit(10) }
    func startDrill() {
      guard DispatchTime.now() < readyBy else { print("Drill page not ready"); exit(10) }
      if web.isLoading {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { startDrill() }
        return
      }
      web.evaluateJavaScript("""
        (()=>{
          if(window.pendingDrillScenario)throw Error('overlapping drill scenarios')
          if(!document.querySelector('.brand'))return false
          window.drillScenarioState='pending'
          window.pendingDrillScenario=(async()=>{
            const [vault,other]=\(arguments)
            \(smokePrelude)
            \(drillScenario)
            if(window.pendingDrillReply)throw Error('unfinished drill review')
          })()
          window.pendingDrillScenario.then(
            ()=>{window.drillScenarioState='passed'},
            ()=>{window.drillScenarioState='failed'})
          return true
        })()
        """) { value, error in
          guard error == nil, let started = value as? Bool else {
            print("Drill startup failed", (error as NSError?)?.code ?? -1)
            exit(10)
          }
          if started { pollDrill() }
          else { DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { startDrill() } }
        }
    }
    startDrill()
    return
  }
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--disclosure" {
    check("""
      const views=JSON.parse(cases)
      click('[data-page=drives]')
      await wait(()=>one('.manageDrive'))
      click('.manageDrive')
      click('.clientDisclosure')
      for(const view of views){
        const provider=one('.disclosureProvider')
        const inventory=one('.disclosureInventory')
        if(!provider||provider.value||inventory.checked||!inventory.disabled||!one('.reviewDisclosure').disabled)
          throw Error('unexpected default scope')
        if(one('dialog textarea,dialog input:not([type=checkbox])'))throw Error('prompt input in preview')
        const choose=value=>{
          provider.value=value
          provider.dispatchEvent(new Event('change'))
        }
        choose(view.provider==='codex'?'claude':'codex')
        inventory.click()
        if(!inventory.checked)throw Error('inventory unavailable')
        choose(view.provider)
        if(inventory.checked||inventory.disabled||one('.reviewDisclosure').disabled)
          throw Error('scope survived a client change')
        if(view.inventory)inventory.click()
        click('.reviewDisclosure')
        await wait(()=>one('.disclosureResult'))
        const text=one('.disclosureResult').innerText
        if(!text.includes(view.client_version)||!text.includes('The recipient is unknown.')||
           !text.includes('Nothing was sent')||!text.includes('Maximum conversation turns')||
           !text.includes(String(view.max_turns)))throw Error('missing sharing boundaries')
        if(one('dialog .primary,dialog input,dialog textarea')||
           ['private-sentinel','prompt-sentinel','model-sentinel','/travel','get_log','apply_plan'].some(v=>text.includes(v)))
          throw Error('unexpected disclosure or live action')
        const rows=Array.from(document.querySelectorAll('.disclosureTool'))
        if(rows.length!==view.permitted.length||view.permitted.some((tool,i)=>!rows[i].textContent.includes(tool)))
          throw Error('wrong tool list')
        if(view!==views.at(-1))click('.adjustDisclosure')
      }
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      """, arguments: ["cases": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0,
          observedOperations == ["list"] + Array(repeating: "disclosure", count: 4)
        else { print(observedOperations); exit(10) }
        print("Native local disclosure scope and adjustment passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--transfer-usage" {
    check("""
      const expected = JSON.parse(summary)
      click('[data-page=drives]')
      await wait(()=>one('.agentJobs'))
      click('.agentJobs')
      await wait(()=>one('.transferUsage'))
      click('.transferUsage')
      for(const refresh of [true,false]){
        await wait(()=>one('.usageRefresh'))
        const sheet=one('dialog')
        if(sheet.querySelector('input,.primary,.confirmAction')||
           ['private-sentinel','019246fc-','usage.json'].some(value=>sheet.textContent.includes(value)))
          throw Error('private accounting details or unexpected controls')
        if(expected){
          if(one('.usageDay')?.textContent!==expected.utc_day+' UTC'||one('.usageUnavailable'))
            throw Error('expected UTC day')
          for(const [selector,count] of [['.usageLimit',expected.limit_bytes],
            ['.usageCharged',expected.charged_bytes],['.usageReserved',expected.reserved_bytes],
            ['.usageRemaining',expected.remaining_bytes]])
            if(!one(selector)?.textContent.includes(String(count)))throw Error('wrong allowance '+selector)
        }else if(!one('.usageUnavailable[role=alert]')||
          one('.usageDay,.usageLimit,.usageCharged,.usageReserved,.usageRemaining'))
          throw Error('unverified allowance presented')
        if(refresh){
          const previous=one('.usageRefresh')
          previous.click()
          await wait(()=>!previous.isConnected)
        }
      }
      click('.usageBack')
      await wait(()=>one('.jobsPage'))
      """, arguments: ["summary": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0,
          observedOperations == ["list", "jobs", "transferusage", "transferusage", "jobs"]
        else { print(observedOperations); exit(10) }
        print("Native transfer allowance and refresh passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 3, CommandLine.arguments[2] == "--client-change" {
    check("""
      click('[data-page=drives]')
      const select=(selector,value)=>{
        const field=one(selector)
        field.value=value
        field.dispatchEvent(new Event('change'))
      }
      for(const [client,change] of [['codex','enable'],['claude-code','disable'],
          ['codex','disconnect'],['claude-code','disconnect']]){
        await wait(()=>one('.manageDrive'))
        click('.manageDrive')
        click('.connectClient')
        click('.manageClient')
        if(!one('.clientChange').disabled || !one('.reviewClient').disabled)throw Error('default action')
        select('.clientChoice','codex')
        select('.clientChange','disconnect')
        select('.clientChoice',client)
        if(one('.clientChange').value || !one('.reviewClient').disabled)throw Error('retained change')
        select('.clientChange',change)
        const disconnect=change==='disconnect'
        const phrase=change.toUpperCase()+' '+client+(disconnect?'':' INVENTORY')
        for(const cancel of [true,false]){
          click('.reviewClient')
          await wait(()=>one('.clientReview,.clientError'))
          if(!one('.clientChangeDetails') || !one('.clientReview').innerText.includes(phrase) ||
            !!one('.approveClient.danger')!==disconnect || document.activeElement!==one('.cancelClient') ||
            !one('.approveClient').disabled)throw Error(one('dialog').innerText)
          const type=value=>{
            const field=one('.clientConfirmation')
            field.value=value
            field.dispatchEvent(new Event('input'))
          }
          type(phrase+' ')
          if(!one('.approveClient').disabled)throw Error('inexact change')
          type(phrase)
          if(one('.approveClient').disabled)throw Error('exact change refused')
          if(cancel){
            click('.cancelClient')
            await wait(()=>one('.reviewClient'))
          }else{
            click('.approveClient')
            await wait(()=>one('.clientChanged,.clientError'))
            if(!one('.clientChanged'))throw Error(one('dialog').innerText)
            click('dialog .actions button')
            await wait(()=>!one('dialog[open]'))
          }
        }
      }
      """) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let change = ["changeclient", "cancel", "changeclient", "approve"]
        guard host.process.terminationStatus == 0, observedOperations == ["list"] + change + change + change + change
        else { print(observedOperations); exit(10) }
        print("Both inventory changes and client disconnects passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 3, CommandLine.arguments[2] == "--client-install" {
    check("""
      click('[data-page=drives]')
      for(const client of ['codex','claude-code']){
        await wait(()=>one('.manageDrive'))
        click('.manageDrive')
        click('.connectClient')
        const select=one('.clientChoice'), inventory=one('.clientInventory')
        const choose=value=>{select.value=value;select.dispatchEvent(new Event('change'))}
        if(select.value||inventory.checked||!one('.reviewClient').disabled)
          throw Error('client must be explicit')
        choose('codex')
        click('.clientInventory')
        choose('claude-code')
        if(inventory.checked)throw Error('permission moved between clients')
        choose(client)
        const allow=client==='claude-code'
        if(allow)click('.clientInventory')
        for(const cancel of [true,false]){
          click('.reviewClient')
          await wait(()=>one('.clientReview,.clientError'))
          const details=one('.clientReview')
          if(!details)throw Error(one('dialog').innerText)
          if(document.activeElement!==one('.cancelClient')||!one('.approveClient').disabled||
             details.innerText.includes('private-sentinel')||
             !details.innerText.includes('--level look')||
             details.innerText.includes('--allow-inventory')!==allow)
            throw Error('incorrect client registration review')
          const type=text=>{
            const field=one('.clientConfirmation')
            field.value=text
            field.dispatchEvent(new Event('input'))
          }
          const prefix='INSTALL '+client
          type(prefix+(allow?'':' INVENTORY'))
          if(!one('.approveClient').disabled)throw Error('scope mix-up')
          type(prefix+(allow?' INVENTORY':''))
          if(one('.approveClient').disabled)throw Error('matching consent refused')
          if(cancel){
            click('.cancelClient')
            await wait(()=>one('.reviewClient'))
          }else{
            click('.approveClient')
            await wait(()=>one('.clientInstalled,.clientError'))
            if(!one('.clientInstalled'))throw Error(one('dialog').innerText)
            click('dialog .actions button')
            await wait(()=>!one('dialog[open]'))
          }
        }
      }
      """) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let installs = ["installclient", "cancel", "installclient", "approve"]
        guard host.process.terminationStatus == 0, observedOperations == ["list"] + installs + installs
        else { print(observedOperations); exit(10) }
        print("Client review, scope, cancellation and typed approvals passed")
        exit(0)
    }
    return
  }
  func snapshot(_ name: String, _ next: @escaping () -> Void) {
    web.takeSnapshot(with: nil) { image, _ in
      guard let tiff = image?.tiffRepresentation,
        let data = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:])
      else { exit(2) }
      do { try data.write(to: dir.appendingPathComponent(name + ".png")) } catch { exit(3) }
      next()
    }
  }
  // Independent of the bundled catalogue and the Python driver's checks.
  let helperPin = """
    const pin=gemma ? {
      repo:'ggml-org/gemma-4-E2B-it-GGUF', revision:'2a8538c2e2d4687953a86c422c7c623cfd022880',
      path:'gemma-4-E2B-it-Q4_0.gguf', size:2841481184, total:2841481832,
      digest:'8e30dff3ac4c8434c49a7036fa15564bdbb6044e42bf04550bf1a096ad7e6a52',
      cardSize:648, cardHash:'2d7be82356300ede51384b06b9d8045fd7b7d932'
    } : {
      repo:'unsloth/Qwen3.5-2B-GGUF', revision:'f6d5376be1edb4d416d56da11e5397a961aca8ae',
      path:'Qwen3.5-2B-Q4_K_M.gguf', size:1280835840, total:1280899899,
      digest:'aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223',
      cardSize:64059, cardHash:'2780db422ff7e0da439d56b040e67cd53d931222'
    }
    const helperRow=()=>{
      const rows=Array.from(document.querySelectorAll('.helperCandidate'))
        .filter(row=>row.querySelector('h3')?.textContent===pin.repo)
      if(rows.length!==1||![pin.revision,pin.path,pin.digest].every(v=>rows[0].textContent.includes(v)))
        throw Error('unexpected helper identity')
      return rows[0]
    }
    """
  if CommandLine.arguments.count == 5, ["--verified-helper","--verified-gemma"].contains(CommandLine.arguments[2]) {
    let gemma = CommandLine.arguments[2] == "--verified-gemma"
    guard let drive = UUID(uuidString: CommandLine.arguments[3]),
          let model = UUID(uuidString: CommandLine.arguments[4]),
          !gemma || ProcessInfo.processInfo.environment["RELIQUARY_OFFLINE"] == "1" else { exit(10) }
    check(
      """
      \(helperPin)
      await wait(()=>one('[data-page=drives]'))
      click('[data-page=drives]')
      await wait(()=>one('.manageDrive'))
      click('.manageDrive')
      click('.helpers')
      await wait(()=>one('.helperInventory'),3600)
      const candidate=helperRow()
      if(!candidate?.querySelector('.helperCopies')||candidate.querySelector('.helperDownload'))
        throw Error('missing verified helper')
      candidate.querySelector('.helperCopies').click()
      await wait(()=>one('.inspectSaved'),3600)
      const identity=one('dialog .identity')?.textContent
      if(!identity?.includes(expectedModel)||!identity.includes(expectedDrive))
        throw Error('wrong helper identity')
      click('.inspectSaved')
      await wait(()=>one('dialog .success')&&(gemma||one('.runCheck')),3600)
      click('dialog details summary')
      await wait(()=>one('dialog details pre'))
      const scan=JSON.parse(one('dialog details pre').textContent)
      if(scan.model.id!==expectedModel||scan.vault_id!==expectedDrive||scan.intact!==true||
        scan.integrity_matches!==true||scan.model.confirmed!==true||scan.model.total_bytes!==pin.total)
        throw Error('helper inspection failed')
      if(gemma)return true
      click('.runCheck')
      await wait(()=>one('.runSubmit'))
      one('.runTokens').value='512'
      one('.runTokens').dispatchEvent(new Event('input'))
      click('.runSubmit')
      await wait(()=>one('.runResults'),3600)
      if(!one('.runResults').textContent.includes(expectedModel)||one('.reviewDiagnostic,.reviewServing,.reviewVaultChat'))
        throw Error('unexpected helper runtime offer')
      click('dialog details summary')
      await wait(()=>one('dialog details pre'))
      const report=JSON.parse(one('dialog details pre').textContent)
      if(report.model_id!==expectedModel||report.execution!==false||report.history!==false||report.runtime)
        throw Error('unexpected helper run report')
      if(report.status==='missing_runtime'){
        if(!one('.runProvider')||report.inputs?.context!==512||report.inputs.weight_files!==1||
          report.inputs.weight_bytes!==1280835840)throw Error('incorrect hybrid readiness estimate')
      }else if(report.status!=='too_large'||report.inputs||one('.runProvider')){
        throw Error('unexpected hybrid readiness status')
      }
      """, arguments: ["expectedDrive": drive.uuidString.lowercased(), "expectedModel": model.uuidString.lowercased(), "gemma": gemma]
    ) {
      try? host.input.fileHandleForWriting.close()
      host.process.waitUntilExit()
      guard host.process.terminationStatus == 0,
            observedOperations == ["list", "helpers", "helpercopies", "list", "inspect"] + (gemma ? [] : ["runcheck"])
      else { print(observedOperations); exit(10) }
      print("Offline \(gemma ? "Gemma" : "Qwen") lookup and exact saved copy inspection passed")
      exit(0)
    }
    return
  }
  if journey || (CommandLine.arguments.count == 4 && ["--download-qwen","--download-gemma"].contains(CommandLine.arguments[2])) {
    let downloading = host.process
    let gemma = CommandLine.arguments[2] == "--download-gemma"
    guard let drive = UUID(uuidString: CommandLine.arguments[journey ? 4 : 3]) else { exit(10) }
    check(
      """
      \(helperPin)
      await wait(()=>one('[data-page=drives]'))
      click('[data-page=drives]')
      await wait(()=>one('.manageDrive'))
      click('.manageDrive')
      click('.helpers')
      await wait(()=>one('.helperDownload'))
      helperRow().querySelector('.helperDownload').click()
      click('.reviewHelperDownload')
      await wait(()=>one('.helperDownloadPlan') || one('dialog .error'),1200)
      if(!one('.helperDownloadPlan'))throw Error('helper metadata unavailable')
      click('dialog details details summary')
      await wait(()=>one('dialog details pre'))
      const plan=JSON.parse(one('dialog details pre').textContent)
      const weight=plan.remote.selected.find(f=>f.role==='weights')
      const card=plan.remote.selected.find(f=>f.role==='card')
      if(plan.vault_id!==expectedDrive || plan.execution!==false || plan.disclosure!==false ||
         plan.caller!=='desktop'||plan.input.action!=='hub'||plan.remote.reuse||
         plan.remote.selected.length!==2||plan.download_bytes!==pin.total||plan.remote.bytes!==pin.total||
         plan.input.repo!==pin.repo||plan.input.revision!==pin.revision||plan.input.variant!==pin.path||
         plan.remote.revision!==pin.revision||plan.remote.variant!=='gguf'||
         plan.remote.source_url!=='https://huggingface.co/'+pin.repo+'/tree/'+pin.revision||
         weight?.path!==pin.path||weight.size!==pin.size||weight.algorithm!=='sha256'||weight.hash!==pin.digest||
         card?.path!=='README.md'||card.size!==pin.cardSize||card.algorithm!=='git-blob-sha1'||card.hash!==pin.cardHash)
        throw Error('unexpected helper download')
      click('dialog .primary')
      await wait(()=>one('.openSaved') || one('dialog .error'),24000)
      if(!one('.openSaved'))throw Error('helper download failed')
      if(!gemma){
        const offer=one('.savedProvider')
        if(!offer?.getClientRects().length||offer.disabled)throw Error('missing provider choice')
        click('dialog details summary')
        await wait(()=>one('dialog details pre'))
        const receipt=JSON.parse(one('dialog details pre').textContent)
        if(receipt.vault_id!==expectedDrive||receipt.operation_id!==plan.plan_id||!receipt.model_id)
          throw Error('unexpected download receipt')
        offer.click()
        await wait(()=>one('.providerSubmit')||one('dialog .error'),3600)
        if(!one('.providerSubmit')||one('.providerEngine').value!=='ollama'||
           one('.providerMode').value!=='copy'||one('.providerTokens').value!==''||
           one('.tile')?.dataset.id!==receipt.model_id||!one('dialog').textContent.includes(receipt.model_id)||
           !one('dialog').textContent.includes(expectedDrive)||one('.providerConfirmation,.providerCandidate,.providerLoaded'))
          throw Error('wrong model or inherited provider selection')
        if(journey)return true
        offer.click()
      }
      click('dialog .actions button')
      await wait(()=>one('.tile')&&!one('dialog[open]'))
      click('[data-page=drives]')
      click('.manageDrive')
      click('.helpers')
      await wait(()=>one('.helperInventory'),3600)
      const saved=helperRow()
      if(saved.querySelector('.helperDownload') || !saved.querySelector('.helperCopies') ||
         !saved.innerText.includes('Verified') || saved.innerText.includes('Not verified'))
        throw Error('helper file or entry unverified')
      """, arguments: ["expectedDrive": drive.uuidString.lowercased(), "gemma": gemma, "journey": journey]
    ) {
      if journey {
        continueReceipt(downloading)
        return
      }
      guard observedOperations.filter({ $0 == "approve" }).count == 1,
            observedOperations.suffix(3).elementsEqual(["approve", "list", "helpers"]), picks == 0
      else { print(observedOperations); exit(10) }
      try? host.input.fileHandleForWriting.close()
      host.process.waitUntilExit()
      guard host.process.terminationStatus == 0 else { exit(4) }
      print("Live \(gemma ? "Gemma" : "Qwen") gallery approval, receipt and helper inventory passed")
      exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 2 {
    guard NSApp.applicationIconImage != nil else { exit(5) }
    let browse = """
      await wait(()=>document.querySelectorAll('.tile').length===108)
      const covers=Array.from(document.querySelectorAll('.cover img'))
      if(new Set(covers.map(i=>i.src)).size!==108)throw Error('cover cache')
      await Promise.all(covers.map(i=>{i.loading='eager';return i.decode()}))
      const drawings=new Set(covers.map(i=>{
        const c=document.createElement('canvas')
        c.width=48;c.height=32
        c.getContext('2d').drawImage(i,0,0,48,32)
        return c.toDataURL()
      }))
      if(drawings.size!==108)throw Error('repeated artwork')
      click('.compareModels')
      const picks=Array.from(document.querySelectorAll('dialog .compareChoice'))
      if(picks.length!==108||!one('.comparePreview').disabled)throw Error('comparison initial state')
      for(const box of picks.slice(0,8))box.click()
      if(!picks[8].disabled||one('.comparePreview').disabled)throw Error('comparison limit')
      const find=one('dialog input[type=search]')
      find.value='missing-demo-name'
      find.dispatchEvent(new Event('input'))
      if(picks.filter(box=>box.getClientRects().length).length!==8)throw Error('comparison filter')
      picks[0].click()
      find.value='cedar'
      find.dispatchEvent(new Event('input'))
      const cedar=picks.find(box=>box.closest('label').textContent==='cedar')
      if(!cedar?.getClientRects().length||cedar.disabled)throw Error('comparison search')
      click('dialog .actions button:first-child')
      await wait(()=>!one('dialog[open]'))
      for(const width of [1440,1024,768,360]) {
        await window.webkit.messageHandlers.resize.postMessage(width)
        await wait(()=>innerWidth===width)
        if(document.documentElement.scrollWidth>width)throw Error('overflow '+width)
      }
      await window.webkit.messageHandlers.resize.postMessage(1440)
      await wait(()=>innerWidth===1440)
      const field=one('input[type=search]')
      const search=value=>{field.value=value;field.dispatchEvent(new Event('input'))}
      window.scrollTo(0,document.documentElement.scrollHeight)
      await new Promise(r=>setTimeout(r,150))
      if(field.getBoundingClientRect().top<0)throw Error('search out of reach')
      click('.favorites')
      if(document.querySelectorAll('.tile').length!==2)throw Error('favorite filter')
      click('.collections')
      click('.openCollection')
      if(document.querySelectorAll('.tile').length!==2)throw Error('intersection')
      click('.favorites')
      if(document.querySelectorAll('.tile').length!==3)throw Error('collection')
      click('.chip')
      search('chat alpine')
      if(document.querySelectorAll('.tile').length!==1||one('.model').textContent!=='alpine-chat')throw Error('terms')
      click('.model')
      if(!one('dialog .identity')||one('dialog .identity').open)throw Error('details')
      click('dialog .identity summary')
      click('dialog .specs')
      await wait(()=>one('dialog .headerFacts'))
      if(!one('dialog').innerText.includes('Safetensors')||!one('dialog').innerText.includes('F32'))throw Error('header')
      click('dialog .actions button:last-child')
      click('.filters')
      const size=one('.filterField:last-of-type select')
      size.value='large';size.dispatchEvent(new Event('change'))
      click('dialog .primary')
      if(!one('.empty'))throw Error('size filter')
      click('.empty button')
      click('.filters')
      const copy=one('.filterField select')
      copy.value='remembered';copy.dispatchEvent(new Event('change'))
      click('dialog .primary')
      if(!Array.from(document.querySelectorAll('.model')).some(m=>m.textContent==='dune'))throw Error('backup filter')
      click('.chip')
      search('missing-demo-name')
      if(!one('.empty'))throw Error('empty')
      click('.empty button')
      click('.subhead .sort')
      click('.menu button:nth-child(3)')
      if(one('.model').textContent!=='alpine-chat')throw Error('order')
      search('dune')
      click('.tile>.link')
      click('dialog .primary')
      await wait(()=>one('dialog .success')&&one('dialog .caution'))
      click('dialog .actions button')
      search('cedar')
      click('.tile>.risk')
      click('dialog input[type=radio]')
      click('dialog .primary')
      await wait(()=>one('dialog details')&&one('dialog .primary'))
      if(!one('dialog').innerText.includes('Shared storage'))throw Error('backup risk')
      click('dialog .actions button:first-child')
      await new Promise(r=>setTimeout(r,200))
      search('')
      window.scrollTo(0,0)
      document.activeElement.blur()
      await Promise.all(Array.from(document.images).slice(0,8).map(i=>i.decode()))
      await new Promise(r=>setTimeout(r,300))
      """
    check(
      """
      await wait(()=>document.querySelectorAll('.tile').length===108)
      click('.theme');click('.menu button:nth-child(2)')
      """ + "\n" + browse
    ) {
      snapshot("light") {
        check("click('.theme');click('.menu button:nth-child(3)');\n" + browse) {
          snapshot("dark") {
            try? host.input.fileHandleForWriting.close()
            host.process.waitUntilExit()
            guard host.process.terminationStatus == 0 else { exit(4) }
            print("108 archives passed in light and dark")
            exit(0)
          }
        }
      }
    }
    return
  }
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--alternative" {
    guard ProcessInfo.processInfo.environment["RLQ_FIXTURE_PORT"] != nil else { exit(10) }
    check("""
      const fixture=JSON.parse(fields)
      await wait(()=>one('[data-page=sources]'))
      click('[data-page=sources]')
      const fill=(selector,value)=>{
        const field=one(selector)
        field.value=value
        field.dispatchEvent(new Event('input'))
      }
      // Ordinary direct links still have their own review, with no Hub claim.
      click('.webSource')
      await wait(()=>one('.directURL'))
      fill('.directURL',fixture.url)
      click('dialog .primary')
      await wait(()=>one('dialog .actions button:nth-child(3)'))
      if(one('.alternativeReview')||!one('dialog').textContent.includes(fixture.url))
        throw Error('incorrect direct link review')
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      for(const cancel of [true,false]){
        click('.webSource')
        await wait(()=>one('.useAlternative'))
        if(one('.useAlternative').checked)throw Error('automatic fallback')
        click('.useAlternative')
        fill('.directURL',fixture.url)
        fill('.alternativeRepo',fixture.repo)
        fill('.alternativeRevision',fixture.revision)
        fill('.alternativePath',fixture.path)
        click('.reviewAlternative')
        if(!one('.alternativeError')?.textContent||one('.alternativeReview'))throw Error('missing reference allowed')
        fill('.directSHA',fixture.sha256)
        click('.reviewAlternative')
        await wait(()=>one('.alternativeReview')&&one('.approveAlternative'))
        for(const fact of [fixture.repo,fixture.revision,fixture.path,fixture.sha256,'fixture.invalid'])
          if(!one('dialog').textContent.includes(fact))throw Error('missing original or alternate evidence')
        if(cancel){
          click('dialog .actions button')
          await wait(()=>!one('dialog[open]'))
        }else{
          click('.approveAlternative')
          await wait(()=>one('.alternativeSaved'))
          click('dialog .actions button')
          await wait(()=>!one('dialog[open]')&&document.querySelectorAll('.tile').length===1)
        }
      }
      """, arguments: ["fields": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0,
          observedOperations == ["list", "direct", "cancel", "alternative", "cancel", "alternative", "approve", "list"]
        else { print(observedOperations); exit(10) }
        print("Native separate archive review, cancellation and approval passed")
        exit(0)
    }
    return
  }
  if ProcessInfo.processInfo.environment["RLQ_FIXTURE_PORT"] != nil {
    guard let closedWindow = ProcessInfo.processInfo.environment["RLQ_TEST_CLOSED_WINDOW"],
      let directSHA = ProcessInfo.processInfo.environment["RLQ_TEST_DIRECT_SHA256"]
    else { exit(10) }
    check(
      """
      await wait(()=>document.querySelectorAll('.tile').length===4)
      if (largePreviews) {
        click('[data-page=drives]')
        click('.manageDrive')
        click('.helpers')
        await wait(()=>one('.helperDownload'))
        const qwenDownload=()=>Array.from(document.querySelectorAll('.helperCandidate'))
          .find(row=>row.innerText.includes('Qwen')).querySelector('.helperDownload').click()
        qwenDownload()
        if(document.activeElement!==one('.helperDownloadCancel')||
           !one('.helperDownloadReview').innerText.includes('Hugging Face'))throw Error('helper consent')
        click('.helperDownloadCancel')
        qwenDownload()
        click('.transferSettings summary')
        one('.speedLimit').value='4'
        click('.reviewHelperDownload')
        await wait(()=>one('.helperDownloadPlan'))
        for(const term of ['Qwen3.5-2B-Q4_K_M.gguf','README.md','4MB/s','Download to Travel',
                           'aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223'])
          if(!one('dialog').textContent.includes(term))throw Error('missing helper detail '+term)
        click('dialog .actions button:nth-child(2)')
        await wait(()=>one('.helperDownloadReview'))
        if(one('.speedLimit').value!=='4')throw Error('lost helper limits')
        click('.helperDownloadCancel')
        click('dialog .actions button')
        await wait(()=>!one('dialog[open]'))
        click('[data-page=sources]')
        click('.spacePlan')
        for(const box of document.querySelectorAll('.spaceUses input'))box.checked=box.value==='vision'
        click('dialog .primary')
        await wait(()=>one('.spaceChoice .pinnedReview'))
        const vision=Array.from(document.querySelectorAll('.spaceChoice')).find(c=>c.innerText.includes('SmolVLM'))
        vision.querySelector('.pinnedReview').click()
        if(!one('dialog').innerText.includes('Travel')||!one('dialog').innerText.includes('Hugging Face'))throw Error('missing destination or source')
        click('.transferSettings summary')
        one('.speedLimit').value='3'
        click('dialog .primary')
        await wait(()=>one('dialog .actions button:nth-child(3)'))
        for(const term of ['SmolVLM-500M-Instruct-Q8_0.gguf','mmproj-SmolVLM','README.md','3MB/s','Download to Travel'])
          if(!one('dialog').textContent.includes(term))throw Error('missing pinned detail '+term)
        click('dialog .actions button:nth-child(2)')
        if(one('.speedLimit').value!=='3')throw Error('lost pinned transfer settings')
        click('dialog .actions button')
        await wait(()=>!one('dialog[open]'))
      } else {
        click('[data-page=sources]')
      }
      const enter=term=>{
        const field=one('.sourceFind input')
        field.value=term
        field.dispatchEvent(new Event('input'))
      }
      enter('DeepSeek')
      if(document.querySelectorAll('.sourceCard').length!==1)throw Error('local filter')
      click('.online')
      await wait(()=>one('.sourceTabs button'))
      if(!one('.sourceList article:last-child button').disabled)throw Error('restricted')
      await window.webkit.messageHandlers.resize.postMessage(360)
      await wait(()=>innerWidth===360)
      if(document.documentElement.scrollWidth>360)throw Error('online overflow')
      click('.sourceTabs button:last-child')
      await wait(()=>one('.sourceTabs button:last-child[aria-pressed=true]'))
      await window.webkit.messageHandlers.resize.postMessage(1440)
      await wait(()=>innerWidth===1440)
      click('.sourceList article button')
      await wait(()=>one('dialog .variant'))
      click('.transferSettings summary')
      one('.speedLimit').value='0'
      click('dialog .primary')
      if(!one('.transferSettings .error').textContent)throw Error('invalid rate')
      one('.speedLimit').value='5'
      one('.windowStart').value='22:00'
      click('dialog .primary')
      if(!one('.transferSettings .error').textContent)throw Error('incomplete window')
      one('.windowEnd').value='07:00'
      click('dialog .primary')
      await wait(()=>one('dialog .actions button:nth-child(3)'))
      if(!one('dialog').innerText.includes('5MB/s') || !one('dialog').innerText.includes('22:00-07:00'))throw Error('missing limits')
      if(!one('dialog').textContent.includes('file.bin'))throw Error('review')
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      click('[data-page=models]')
      click('[data-page=sources]')
      if(document.querySelectorAll('.sourceCard').length!==8)throw Error('reset')
      enter('demo')
      click('.sourceFind .primary')
      await wait(()=>document.querySelectorAll('.sourceList article').length===8)
      click('.online')
      await wait(()=>one('.sourceTabs button'))
      click('.sourceList .subhead > button')
      if(document.querySelectorAll('.sourceCard').length!==8)throw Error('catalog return')
      enter('https://huggingface.co/synthetic/input/resolve/main/missing.gguf')
      click('.sourceFind .primary')
      await wait(()=>one('dialog .variant'))
      if(!one('dialog .primary').disabled)throw Error('unrequested fallback')
      click('dialog .actions button')
      enter('synthetic/patterns')
      click('.sourceFind .primary')
      await wait(()=>one('dialog[open] .variant'))
      one('.variant').value='archive'
      one('.variant').dispatchEvent(new Event('change'))
      click('.hubFilters summary')
      one('.hubInclude').value='../outside'
      click('dialog .primary')
      if(!one('.hubFilterError')?.textContent)throw Error('unsafe path accepted')
      one('.hubInclude').value='docs/**'
      one('.hubExclude').value='docs/draft/*'
      click('dialog .primary')
      await wait(()=>one('.hubOmissionNext'))
      click('.hubOmissionDetails summary')
      const omissions=()=>Array.from(document.querySelectorAll('.hubOmissionRow'),row=>row.innerText)
      const firstPage=omissions()
      if(firstPage.length!==16||!one('.hubOmissionPrevious').disabled)throw Error('first page')
      click('.hubOmissionNext')
      const allRows=firstPage.concat(omissions())
      if(!one('.hubOmissionNext').disabled||new Set(allRows).size!==18||
         !allRows.some(row=>row.includes('docs/draft/omit.txt')&&row.includes('Excluded by your filters'))||
         allRows.some(row=>row.includes('keep.txt')))throw Error('omitted files')
      click('.hubOmissionPrevious')
      if(omissions().join()!==firstPage.join())throw Error('pagination')
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      enter('synthetic/input')
      click('.sourceFind .primary')
      await wait(()=>one('dialog[open] .variant'))
      click('.hubFilters summary')
      one('.hubInclude').value='file.bin'
      click('dialog .primary')
      await wait(()=>one('.editHub')&&one('.hubSelection'))
      if(!one('.hubSelection').textContent.includes('file.bin'))throw Error('missing include')
      click('.editHub')
      await wait(()=>one('dialog[open] .hubInclude'))
      if(one('.hubInclude').value!=='file.bin')throw Error('lost selection on edit')
      one('.hubInclude').value='*.bin'
      one('.hubExclude').value='skip.bin'
      const [startTime,endTime]=closedWindow.split('-')
      one('.speedLimit').value='5'
      one('.windowStart').value=startTime
      one('.windowEnd').value=endTime
      const readHub=async()=>{
        await wait(()=>one('.hubSelection')?.textContent.includes('*.bin'))
        click('dialog details details summary')
        await wait(()=>one('dialog details pre'))
        const plan=JSON.parse(one('dialog details pre').textContent)
        const input=plan.input
        if(!plan.plan_id||!plan.plan_hash||input.repo!=='synthetic/input'||input.variant!=='archive'||
           input.include.join()!=='*.bin'||input.exclude.join()!=='skip.bin'||input.limit!=='5MB/s'||
           plan.remote.selected.length!==1||plan.remote.selected[0].path!=='file.bin')
          throw Error('incorrect filtered selection')
        return plan
      }
      click('dialog .primary')
      const interrupted=await readHub()
      if(interrupted.input.between!==closedWindow)throw Error('missing closed schedule')
      const interruptHub=async()=>{
        const spent=one('dialog .primary')
        spent.click()
        // The worker emits determinate progress only after consuming the
        // approval. The closed hours prevent any payload race with SIGUSR1.
        await wait(()=>one('dialog .progress progress[value]'))
        if(one('dialog .progress progress').value!==0)throw Error('scheduled transfer started early')
        click('dialog .actions button')
        await wait(()=>one('.reviewInterruptedHub')||one('dialog .error'))
        if(!one('.reviewInterruptedHub')||!one('.rememberHub')||
           !one('dialog').textContent.includes(interrupted.input.revision)||
           !one('dialog').textContent.includes('synthetic/input')||!spent.disabled||spent.isConnected)
          throw Error('missing interrupted Hub review')
        return spent
      }
      const checkPicker=async()=>{
        await wait(()=>one('dialog[open] .variant'))
        if(one('.variant').value!==interrupted.input.variant||one('.hubInclude').value!=='*.bin'||
           one('.hubExclude').value!=='skip.bin'||one('.speedLimit').value!=='5'||
           one('.windowStart').value!==startTime||one('.windowEnd').value!==endTime||
           !one('dialog').textContent.includes(interrupted.input.revision))
          throw Error('interrupted settings changed')
      }
      const spent=await interruptHub()
      click('.reviewInterruptedHub')
      await checkPicker()
      click('dialog .primary')
      const second=await readHub()
      if(second.input.between!==closedWindow||second.input.revision!==interrupted.input.revision||
         second.vault_id!==interrupted.vault_id||second.plan_id===interrupted.plan_id||
         second.plan_hash===interrupted.plan_hash)throw Error('incorrect immediate retry')
      const spentAgain=await interruptHub()
      click('.rememberHub')
      const checkShortcut=async()=>{
        await wait(()=>one('dialog[open] .savedHubReview')&&one('dialog .forgetHub'))
        if(!one('dialog').textContent.includes('synthetic/input')||
           !one('dialog').textContent.includes(second.input.revision))throw Error('wrong Hub shortcut')
      }
      await checkShortcut()
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      click('.savedHub')
      await checkShortcut()
      click('.savedHubReview')
      await wait(()=>one('dialog[open] .fetchSavedHub'))
      for(const detail of [second.input.revision, '*.bin', 'skip.bin', '5MB/s', closedWindow])
        if(!one('dialog').textContent.includes(detail))throw Error('incomplete saved Hub settings')
      click('.fetchSavedHub')
      await checkPicker()
      one('.windowStart').value=''
      one('.windowEnd').value=''
      click('dialog .primary')
      const fresh=await readHub()
      if(fresh.plan_id===interrupted.plan_id||fresh.plan_hash===interrupted.plan_hash||
         fresh.vault_id!==interrupted.vault_id||fresh.input.revision!==interrupted.input.revision||
         fresh.plan_id===second.plan_id||fresh.plan_hash===second.plan_hash||
         fresh.input.between!==undefined)throw Error('interrupted approval reused')
      spent.click()
      spentAgain.click()
      click('dialog .primary')
      await inspectReceipt(5)
      click('[data-page=sources]')
      click('.savedHub')
      await wait(()=>one('dialog[open] .forgetHub'))
      click('.forgetHub')
      await wait(()=>one('.forgetHubInput')&&one('.confirmForgetHub'))
      if(!one('.confirmForgetHub').disabled)throw Error('missing shortcut removal confirmation')
      for(const text of ['REMOVE ', 'REMOVE']){
        one('.forgetHubInput').value=text
        one('.forgetHubInput').dispatchEvent(new Event('input'))
        if(one('.confirmForgetHub').disabled===(text==='REMOVE'))throw Error('inexact removal confirmation')
      }
      click('.confirmForgetHub')
      await wait(()=>!one('dialog[open]'))
      click('.sourceChanges')
      await wait(()=>one('.checkSources'))
      if(one('.sourceObservation'))throw Error('history should be empty')
      click('.checkSources')
      await wait(()=>one('.approveSources'))
      if(!one('.sourceTarget').textContent.includes('synthetic/input')||
        !one('dialog').textContent.includes('huggingface.co'))throw Error('missing consent details')
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      click('.sourceChanges')
      await wait(()=>one('.checkSources'))
      click('.checkSources')
      await wait(()=>one('.approveSources'))
      click('.approveSources')
      await wait(()=>one('.sourceObservation'))
      if(!one('.sourceObservation').textContent.includes('custom')||
        !one('.sourceObservation').textContent.includes('Available'))throw Error('missing observation')
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      click('.starterPacks')
      click('.openPack')
      await wait(()=>one('.packEntry'))
      if(!one('dialog').textContent.includes('Local trial')||
        !one('.packEntry').textContent.includes('synthetic/input'))throw Error('pack contents')
      click('.reviewPack')
      await wait(()=>one('.approvePack'))
      if(!one('dialog').innerText.includes('custom')||!one('dialog').innerText.includes('Reuse on Travel'))throw Error('pack reuse')
      click('.approvePack')
      await wait(()=>one('dialog .success')&&one('.savedRuntimes'))
      click('dialog .actions button')
      await wait(()=>one('.tile')&&!one('dialog[open]'))
      if(document.querySelectorAll('.tile').length!==5)throw Error('duplicated model')
      click('[data-page=sources]')
      enter('https://fixture.invalid/desktop.bin')
      click('.sourceFind .primary')
      await wait(()=>one('dialog[open] input[type=url]'))
      click('.transferSettings summary')
      one('.windowStart').value='22:00'
      one('.windowEnd').value='07:00'
      click('dialog .primary')
      if(!one('.transferSettings .error').textContent.includes('SHA-256'))throw Error('direct schedule digest')
      one('.directSHA').value=directSHA
      one('.speedLimit').value='2'
      one('.windowStart').value=startTime
      one('.windowEnd').value=endTime
      click('dialog .primary')
      await wait(()=>one('dialog details details summary'))
      click('dialog details details summary')
      await wait(()=>one('dialog details pre'))
      const directPlan=JSON.parse(one('dialog details pre').textContent)
      if(directPlan.input.between!==closedWindow)throw Error('missing direct window')
      const spentDirect=one('dialog .primary')
      spentDirect.click()
      await wait(()=>one('dialog .progress progress[value]'))
      if(one('dialog .progress progress').value!==0)throw Error('direct started early')
      click('dialog .actions button')
      await wait(()=>one('dialog[open] .reviewInterruptedWeb'))
      if(one('.rememberHub')||spentDirect.isConnected||!spentDirect.disabled||
         one('dialog').textContent.includes('fixture.invalid'))throw Error('invalid direct interruption')
      click('.reviewInterruptedWeb')
      await wait(()=>one('dialog .directURL'))
      if(one('.directURL').value!=='https://fixture.invalid/desktop.bin'||one('.directSHA').value!==directSHA||
         one('.speedLimit').value!=='2'||one('.windowStart').value!==startTime||one('.windowEnd').value!==endTime)
        throw Error('direct settings changed')
      spentDirect.click()
      one('.windowStart').value=one('.windowEnd').value=''
      one('.speedLimit').value='2'
      click('dialog .primary')
      await wait(()=>one('dialog .actions button:nth-child(3)'))
      click('dialog details details summary')
      await wait(()=>one('dialog details pre'))
      const newDirect=JSON.parse(one('dialog details pre').textContent)
      if(newDirect.plan_id===directPlan.plan_id||newDirect.plan_hash===directPlan.plan_hash||
         newDirect.vault_id!==directPlan.vault_id||newDirect.input.between!==undefined)throw Error('stale direct review')
      if(!one('dialog').innerText.includes('2MB/s'))throw Error('direct rate')
      if(!one('dialog').textContent.includes('desktop.bin'))throw Error('direct review')
      click('dialog .primary')
      await inspectReceipt(6)
      click('[data-page=sources]')
      click('.cacheTools button:nth-child(2)')
      click('dialog .actions button:nth-child(2)')
      await wait(()=>one('dialog .candidate'))
      click('dialog .candidate')
      await wait(()=>one('dialog details') && one('dialog .primary'))
      if(!one('dialog').textContent.includes('native-sample'))throw Error('library selection')
      click('dialog .primary')
      await wait(()=>one('dialog .success') && one('.openSaved'))
      click('.savedRuntimes')
      await wait(()=>one('.installRuntime'))
      if(one('.runtimeRelease')||one('.approveRuntime'))throw Error('unexpected runtime lookup or approval')
      click('dialog .actions button')
      await wait(()=>document.querySelectorAll('.tile').length===7)
      Array.from(document.querySelectorAll('.model')).find(b=>b.innerText.includes('native-sample')).click()
      click('.memoryFit')
      one('.machine').value='32GB Mac'
      one('.tokens').value='8192'
      click('dialog .primary')
      await wait(()=>one('dialog .error')?.textContent.includes('4096'))
      one('.tokens').value='2048'
      click('dialog .primary')
      await wait(()=>one('.fitRow'))
      if(!one('.fitRow').innerText.includes('2048') || !one('.fitRow').innerText.includes('graphics memory'))throw Error('fit data')
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      Array.from(document.querySelectorAll('.model')).find(b=>b.innerText.includes('native-sample')).click()
      click('.shrinkCheck')
      one('.machine').value='32GB Mac'
      one('.tokens').value='8192'
      click('dialog .primary')
      await wait(()=>one('dialog .error')?.textContent.includes('4096'))
      one('.tokens').value='2048'
      click('dialog .primary')
      await wait(()=>one('.shrinkTarget'))
      if(!one('.shrinkTarget').innerText.includes('2048')||one('.noBudget'))throw Error('missing target')
      click('dialog .actions button:last-child')
      one('.machine').value='3GB'
      click('dialog .primary')
      await wait(()=>one('.noBudget'))
      if(one('dialog .primary'))throw Error('unexpected conversion action')
      """, arguments: ["largePreviews": ProcessInfo.processInfo.environment["RLQ_SOURCE_FOCUS"] != "1",
                       "closedWindow": closedWindow, "directSHA": directSHA]
    ) {
      try? host.input.fileHandleForWriting.close()
      host.process.waitUntilExit()
      guard host.process.terminationStatus == 0 else { exit(4) }
      let retryFlow = ["hub", "approve", "hub", "approve", "rememberhub", "savedhub", "restorehub", "repository", "hub"]
      guard let retry = observedOperations.lastIndex(of: "hub"), retry + 1 >= retryFlow.count,
        observedOperations[...retry].suffix(retryFlow.count).elementsEqual(retryFlow),
        observedOperations[retry...].prefix(7).elementsEqual(["hub", "approve", "list", "inspect", "runcheck", "savedhub", "forgethub"])
      else { print(observedOperations); exit(10) }
      guard let firstDirect = observedOperations.firstIndex(of: "direct"),
        observedOperations[firstDirect...].prefix(4).elementsEqual(["direct", "approve", "direct", "approve"])
      else { print(observedOperations); exit(10) }
      for op in ["hub", "direct"] {
        guard let start = observedOperations.lastIndex(of: op),
          Array(observedOperations[start...].prefix(5)) == [op, "approve", "list", "inspect", "runcheck"]
        else { print(observedOperations); exit(10) }
      }
      guard let saved = observedOperations.lastIndex(of: "import"),
        observedOperations.filter({ $0 == "engines" }).count == 1,
        !observedOperations.contains("checkengines"),
        observedOperations[saved...].filter({ $0 == "approve" }).count == 1
      else { print(observedOperations); exit(10) }
      print("Native online gallery checks passed")
      exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--finish" {
    guard let model = UUID(uuidString: CommandLine.arguments[3]) else { exit(9) }
    let absent = CommandLine.arguments[4] == "delete-finished"
    check("""
      const model='\(model.uuidString.lowercased())'
      const absent=\(absent)
      const review=async()=>{
        await wait(()=>one('.unfinished'))
        click('.unfinished')
        if(!one('.deletionHint').innerText.includes(model))throw Error('wrong cleanup hint')
        click('.reviewDeletion')
        await wait(()=>one('.confirmation'))
        const text=one('dialog').innerText
        if(!text.includes(model)||text.includes('private-sentinel'))throw Error('cleanup disclosure')
        if(absent){
          if(one('.deletionFile') || !text.includes('RELIQUARY_HOME/drives.json') ||
              !text.includes('No model files will be removed'))throw Error('missing record-only review')
        }else if(document.querySelectorAll('.deletionFile').length!==10 ||
            !text.includes('files/weights.bin') || !text.includes('SHA-256'))throw Error('incomplete cleanup list')
        const type=v=>{one('.confirmation').value=v;one('.confirmation').dispatchEvent(new Event('input'))}
        if(!one('.confirmAction').disabled)throw Error('empty confirmation')
        type(model+'x')
        if(!one('.confirmAction').disabled)throw Error('wrong model')
        type(model)
        if(one('.confirmAction').disabled)throw Error('model confirmation')
      }
      await review()
      click('dialog .actions button:first-child')
      await wait(()=>!one('dialog[open]'))
      await review()
      click('.confirmAction')
      await done()
      await wait(()=>!one('.unfinished')&&!one('dialog[open]'))
      """) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0 else { exit(4) }
        print("Interrupted deletion review passed, record only = \(absent)")
        exit(0)
    }
    return
  }
  func exerciseOllama(_ modelID: String) {
    let mode = deepSeek ? "--ollama-deepseek-import" : qwen25 ? "--ollama-qwen-import" : "--ollama-qwen35-import"
    let pin = trialImports[journey ? mode : CommandLine.arguments[2]]
    let importing = pin != nil
    let inventoryTrial = CommandLine.arguments[2] == "--ollama-inventory"
    let askQwen35 = (journey && mode == "--ollama-qwen35-import") || CommandLine.arguments[2] == "--ollama-qwen35-import"
    let publicModel = importing || ["--ollama-qwen", "--ollama-inventory", "--ollama-public"].contains(CommandLine.arguments[2])
    let estimateID = CommandLine.arguments[2] == "--ollama-memory" || inventoryTrial
      ? ProcessInfo.processInfo.environment["RLQ_TEST_ESTIMATE_ID"] ?? "" : ""
    let restartTest = CommandLine.arguments[2] == "--ollama-memory" || (publicModel && !importing)
    if importing {
      // Foundation can shorten /private/tmp to /tmp on macOS.
      func canonical(_ path: String) -> Bool {
        guard let resolved = realpath(path, nil) else { return false }
        defer { free(resolved) }
        return String(validatingCString: resolved) == path
      }
      let store = URL(fileURLWithPath: CommandLine.arguments[3])
      guard ProcessInfo.processInfo.environment["HOME"] == dir.path,
        canonical(dir.path), canonical(store.path),
        store.path == CommandLine.arguments[3], store.lastPathComponent == "models",
        store.path.hasPrefix(dir.path + "/")
      else { exit(10) }
    }
    let history = dir.appendingPathComponent("state/chat-history").path
    if publicModel {
      guard ProcessInfo.processInfo.environment["RELIQUARY_HOME"] == dir.appendingPathComponent("state").path,
        !FileManager.default.fileExists(atPath: history) else { exit(10) }
    }
    check("""
      const tokens=inventoryTrial?'8192':'512'
      const deadline=publicModel?2400:500
      await wait(()=>one('.tile'),deadline)
      const selected=Array.from(document.querySelectorAll('.tile')).filter(tile=>tile.dataset.id===modelID)
      if(selected.length!==1)throw Error('expected one saved copy')
      if(!journey)selected[0].querySelector('.cover').click()
      const address='127.0.0.1:11434'
      const enter=(selector,value)=>{
        const field=one(selector)
        field.value=value
        field.dispatchEvent(new Event('input'))
      }
      if(journey){
        if(!one('.providerSubmit')||!one('dialog').textContent.includes(modelID))throw Error('receipt changed')
        enter('.providerTokens',tokens)
      }else if(publicModel){
        click('.runCheck')
        await wait(()=>one('.runTokens'))
        enter('.runTokens',tokens)
        click('.runSubmit')
        await wait(()=>one('.runResults'),deadline)
        if(!one('.runResults').textContent.includes(modelID))throw Error('wrong model in run preview')
        click('.runProvider')
        await wait(()=>one('.providerSubmit'))
        if(one('.providerTokens').value!==tokens)throw Error('provider context was not carried forward')
      }else click('.providerCheck')
      const review=async(fromEstimate=false,checkAbsence=false)=>{
        await wait(()=>one('.providerSubmit'))
        if(one('.providerEngine').value!=='ollama')throw Error('unexpected provider')
        enter('.providerTokens',tokens)
        if(fromEstimate){
          click('.providerSubmit')
          await wait(()=>one('.providerResults'),deadline)
          if(!one('.providerFindCopy')||!one('.ollamaImport')||one('.ollamaChat,.ollamaMemoryManage'))
            throw Error('expected only unapproved copy choices')
          click('.providerFindCopy')
          await wait(()=>one('.providerMatch'),deadline)
          if(one('.providerCandidate,.ollamaMemoryReview,.ollamaChatReview,.ollamaAskReview'))
            throw Error('estimate verification did not stop for separate consent')
        }else{
          click('.providerFolder')
          await wait(()=>one('.providerCandidate'),deadline)
          if(publicModel){
            click('.providerHints')
            await wait(()=>one('.providerCandidate .providerHint'),deadline)
            if(one('.providerMatch,.ollamaMemoryManage,.ollamaChat'))throw Error('unverified hint permitted action')
          }
          if(document.querySelectorAll('.providerCandidate').length!==1)throw Error('ambiguous provider fixture')
          click('.providerCandidate')
        }
        await wait(()=>one('.providerResults'),deadline)
        if(!one('.providerMatch')||!one('.ollamaMemoryManage'))throw Error('matched tested provider required')
        if(checkAbsence){
          click('.providerLoaded')
          await wait(()=>one('.providerInquiry'))
          const field=one('.providerConfirmation')
          if(field.value||!one('.providerConfirm').disabled)throw Error('inventory approval reused')
          enter('.providerConfirmation',address)
          click('.providerConfirm')
          await wait(()=>one('.providerNotLoaded'),deadline)
          if(field.value||!one('.providerNotLoaded').textContent.includes(modelID)||
             document.activeElement!==one('.providerCancel')||!one('.providerReviewLoad')||
             one('.ollamaMemoryManage,.ollamaAsk,.ollamaChat,.providerInventoryMatch,.ollamaMemoryReview'))
            throw Error('unloaded model offered the wrong action')
          click('.providerReviewLoad')
        }else click('.ollamaMemoryManage')
        await checkMemory(checkAbsence)
      }
      const checkMemory=async(loadOnly=false)=>{
        await wait(()=>one('.ollamaMemoryReview'),deadline)
        const text=one('.ollamaMemoryReview').textContent
        for(const value of [modelID,storePath,address,tokens]){
          if(!text.includes(value))throw Error('incomplete memory review')
        }
        if(document.activeElement!==one('.ollamaMemoryCancel')||!one('.ollamaMemoryApply').disabled||
          !one('.ollamaMemoryConfirmation').disabled||!one('input.ollamaLoad[type=radio]')||
          (loadOnly?!!one('.ollamaUnload,.ollamaChat,.ollamaAsk'):!one('input.ollamaUnload[type=radio]'))||
          one('.ollamaLoad').checked||one('.ollamaUnload')?.checked||one('.ollamaMemoryConfirmation').value)
          throw Error('memory review must default to cancel without preselection')
      }
      const confirm=(action)=>{
        const field='.ollamaMemoryConfirmation'
        const apply=one('.ollamaMemoryApply')
        click(action==='LOAD'?'.ollamaLoad':'.ollamaUnload')
        if(!apply.disabled||one(field).disabled||one(field).value)throw Error('memory selection was not reset')
        enter(field,address)
        if(!apply.disabled)throw Error('endpoint without action accepted')
        enter(field,action+' '+address+'0')
        if(!apply.disabled)throw Error('wrong endpoint accepted')
        enter(field,action+' '+address)
        if(apply.disabled)throw Error('correct confirmation refused')
      }
      const expectResult=async loaded=>{
        click('.ollamaMemoryApply')
        await wait(()=>one('.ollamaMemoryResult')||one('.ollamaMemoryError'),deadline)
        if(!one('.ollamaChanged')||!one(loaded?'.ollamaLoaded':'.ollamaUnloaded')||
          !one('.ollamaMemoryManage')||!!one('.ollamaChat')!==loaded)throw Error('incorrect memory result')
      }
      if(importing){
        if(one('.providerEngine').value!=='ollama'||one('.providerMode').value!=='copy')
          throw Error('expected an Ollama copy estimate')
        click('.providerSubmit')
        await wait(()=>one('.providerResults'),deadline)
        if(!one('.providerResults').textContent.includes(modelID)||!one('.ollamaImport'))
          throw Error('unexpected estimate')
        click('.ollamaImport')
        await wait(()=>one('.ollamaReview'),deadline)
        const addressField=one('.ollamaConfirmation')
        const approve=one('.ollamaApprove')
        if(document.activeElement!==one('.ollamaCancel')||addressField.value||!approve.disabled)
          throw Error('import review did not start unconfirmed')
        click('dialog details summary')
        await wait(()=>one('dialog details pre'))
        const plan=JSON.parse(one('dialog details pre').textContent)
        const tag='reliquary/'+plan.plan_id
        if(plan.input.action!=='import_ollama'||plan.input.model!==modelID||plan.input.port!==11434||
          plan.input.context!==Number(tokens)||
          !Array.from(document.querySelectorAll('.ollamaReview .fact bdi')).some(v=>v.textContent===tokens)||
          plan.destination!==address+'/'+tag||plan.files.length!==1||plan.files[0].path!=='weights.gguf'||
          plan.files[0].sha256!==digest||plan.files[0].size!==pinnedSize||plan.copy_bytes!==pinnedSize)
          throw Error('unexpected public model copy plan')
        for(const value of [storePath,modelID,address,digest,tag]){
          if(!one('.ollamaReview').textContent.includes(value))throw Error('incomplete import review')
        }
        enter('.ollamaConfirmation',address+'0')
        if(!approve.disabled)throw Error('wrong import address accepted')
        enter('.ollamaConfirmation',address)
        if(approve.disabled)throw Error('import consent rejected')
        click('.ollamaApprove')
        await wait(()=>one('.ollamaImported'),deadline)
        if(!one('.ollamaImported').textContent.includes(tag)||!one('dialog').textContent.includes(modelID)||
          !one('.ollamaContinue')||one('.ollamaChat')||one('.ollamaMemoryReview'))
          throw Error('expected a separate memory review after import')
        click('.ollamaContinue')
        await checkMemory()
        if(one('.ollamaMemoryConfirmation').value||
          !one('.ollamaMemoryReview').textContent.includes('manifests/registry.ollama.ai/'+tag+'/latest'))
          throw Error('expected the imported tag with fresh consent')
      }else{
        await review()
        confirm('LOAD')
        confirm('UNLOAD')
        click('.ollamaMemoryCancel')
        if(inventoryTrial){
          await wait(()=>one('.providerQuickVerify'),deadline)
          if(one('.providerTokens').value!==tokens)throw Error('lost inventory context')
          click('.providerQuickVerify')
          await wait(()=>one('.providerResults'),deadline)
          if(!one('.providerMatch')||!one('.ollamaMemoryManage')||one('.ollamaMemoryReview,.ollamaAskReview'))
            throw Error('quick verification did not stop for separate approval')
          click('.ollamaMemoryManage')
          await checkMemory()
        }else if(!publicModel&&restartTest){
          await review(false,true)
          confirm('LOAD')
          click('.ollamaMemoryCancel')
          await review(false,true)
        }else await review(publicModel,publicModel)
      }
      confirm('LOAD')
      await expectResult(true)
      if(inventoryTrial){
        click('.ollamaAsk')
        await wait(()=>one('.ollamaAskReview'),deadline)
        const field=one('.ollamaAskPrompt'), typed=one('.ollamaAskConfirmation')
        const scope=one('.ollamaAskInventory'), send=one('.ollamaAskSend')
        if(field.value||typed.value||scope.checked||!one('.ollamaAskQuestionScope')?.checked||
           !send.disabled||document.activeElement!==one('.ollamaAskCancel'))
          throw Error('expected fresh consent')
        enter('.ollamaAskPrompt','What is the exact model ID of my only saved model? Give only the ID.')
        enter('.ollamaAskConfirmation','ASK '+address)
        if(send.disabled)throw Error('missing question option')
        for(const [selector,phrase,stale] of [['.ollamaAskModels','MODELS','ASK'],['.ollamaAskDrives','DRIVES','MODELS']]){
          click(selector)
          if(!one(selector).checked||scope.checked||typed.value||!send.disabled)throw Error('scope retained consent')
          enter('.ollamaAskConfirmation',stale+' '+address)
          if(!send.disabled)throw Error('stale scope accepted')
          enter('.ollamaAskConfirmation',phrase+' '+address)
          if(send.disabled)throw Error('narrow scope refused')
        }
        scope.click()
        if(typed.value||!send.disabled)throw Error('inventory inherited drive consent')
        enter('.ollamaAskConfirmation','DRIVES '+address)
        if(!send.disabled)throw Error('inventory accepted drive consent')
        enter('.ollamaAskConfirmation','INVENTORY '+address)
        if(send.disabled)throw Error('inventory scope refused')
        click('.askPreview')
        await wait(()=>one('.askPreviewResult'),deadline)
        if(document.querySelectorAll('.askPreviewAction').length!==1||
           one('.askPreviewAction').textContent!=='List saved models'||send.disabled)
          throw Error('lost first-turn listing preview')
        click('.ollamaAskSend')
        await wait(()=>one('.ollamaAskResult')||one('.ollamaAskError'),deadline)
        const panel=one('.ollamaAskResult')
        const checks=document.querySelectorAll('.ollamaAskInspection')
        const correct=panel&&one('#sheetTitle').textContent==='Ollama’s answer'&&
          one('.ollamaAskText')?.textContent===modelID&&checks.length===1&&
          checks[0].textContent==='Listed saved models'&&!one('.ollamaAskSummary')
        if(!panel||field.value||typed.value||scope.checked)throw Error('uncleared inventory question')
        click('.ollamaAskAgain')
        await wait(()=>one('.ollamaAskReview'),deadline)
        if(panel.textContent||!one('.ollamaAskQuestionScope').checked||one('.ollamaAskConfirmation').value||
           one('.ollamaAskPrompt').value||!one('.ollamaAskSend').disabled)throw Error('retained inventory grant')
        enter('.ollamaAskPrompt','What is the capital of France? Reply with just the city name.')
        enter('.ollamaAskConfirmation','ASK '+address)
        click('.ollamaAskSend')
        await wait(()=>one('.ollamaAskResult')||one('.ollamaAskError'),deadline)
        const next=one('.ollamaAskResult')
        const isolated=next&&!one('.ollamaAskInspection')&&next.textContent.includes('No inventory checks were performed.')&&
          /^Paris[.]?$/i.test(one('.ollamaAskText')?.textContent.trim())
        let estimateOK = !estimateID
        if(estimateID){
          click('.ollamaAskAgain')
          await wait(()=>one('.ollamaAskReview'),deadline)
          if(!one('.ollamaAskQuestionScope').checked||one('.ollamaAskConfirmation').value||
             one('.ollamaAskPrompt').value||next.textContent)throw Error('retained prior question')
          enter('.ollamaAskPrompt','Check the selected cached archive estimate once. Return only the exact download_bytes number in digits.')
          click('.ollamaAskEstimate')
          await wait(()=>one('.askEstimateChoice'),deadline)
          if(document.querySelectorAll('.askEstimateChoice').length!==1||
             !one('.askEstimateRow').textContent.includes(estimateID))throw Error('wrong estimate')
          click('.askEstimateChoice')
          click('.askPreview')
          await wait(()=>one('.askPreviewAction'),deadline)
          if(document.querySelectorAll('.askPreviewAction').length!==1||
             one('.askPreviewAction').textContent!=='Read the selected cached download estimate')
            throw Error('wrong estimate scope')
          enter('.ollamaAskConfirmation','ESTIMATE '+address)
          click('.ollamaAskSend')
          await wait(()=>one('.ollamaAskResult')||one('.ollamaAskError'),deadline)
          estimateOK=estimateBytes.length>0&&one('.ollamaAskText')?.textContent.trim()===estimateBytes&&
            document.querySelectorAll('.ollamaAskInspection').length===1&&
            one('.ollamaAskInspection')?.textContent==='Read the cached download estimate'
        }
        click('.ollamaMemoryManage')
        await checkMemory()
        if(next.textContent)throw Error('question retained at unload')
        confirm('UNLOAD')
        await expectResult(false)
        click('dialog .actions button')
        await wait(()=>!one('dialog[open]'))
        if(!correct||!isolated)throw Error('incorrect inspection or answer')
        if(!estimateOK)throw Error('incorrect cached estimate or inspection count')
        return
      }
      let privateResult=null, askAnswered=true
      if(askQwen35){
        click('.ollamaAsk')
        await wait(()=>one('.ollamaAskReview'),deadline)
        const scope=one('.ollamaAskInventory'), field=one('.ollamaAskPrompt')
        const typed=one('.ollamaAskConfirmation'), send=one('.ollamaAskSend')
        const reviewText=one('.ollamaAskReview').textContent
        if(document.activeElement!==one('.ollamaAskCancel')||scope.checked||field.value||typed.value||
          !send.disabled||!reviewText.includes(modelID)||!reviewText.includes(address))
          throw Error('expected a separate question-only review')
        enter('.ollamaAskPrompt','What is the capital of France? Reply with just the city name.')
        if(!send.disabled)throw Error('missing question consent')
        enter('.ollamaAskConfirmation','ASK '+address)
        if(scope.checked||send.disabled)throw Error('incorrect question scope')
        click('.askPreview')
        await wait(()=>one('.askPreviewNone'),deadline)
        if(send.disabled||one('.askPreviewAction'))throw Error('unexpected question permission')
        click('.ollamaAskSend')
        await wait(()=>one('.ollamaAskResult')||one('.ollamaAskError'),deadline)
        privateResult=one('.ollamaAskResult')
        if(!privateResult||field.value||typed.value||scope.checked||one('.ollamaAskInspection')||
          !privateResult.textContent.includes('No inventory checks were performed.')||!one('.ollamaChat'))
          throw Error('unexpected question result or inventory access')
        askAnswered=one('#sheetTitle').textContent==='Ollama’s answer'&&
          /^Paris[.]?$/i.test(one('.ollamaAskText')?.textContent.trim())
      }else if(!publicModel){
        const inspect=expectedReply!=='A'
        click('.ollamaAsk')
        await wait(()=>one('.ollamaAskReview'))
        const inventory=one('.ollamaAskInventory')
        const send=one('.ollamaAskSend')
        const typed=one('.ollamaAskConfirmation')
        if(document.activeElement!==one('.ollamaAskCancel')||inventory.checked||typed.value||!send.disabled)
          throw Error('Ask must begin with no inventory permission or confirmation')
        enter('.ollamaAskPrompt',inspect?'List saved models':'sample')
        enter('.ollamaAskConfirmation','ASK '+address)
        if(send.disabled)throw Error('ordinary question refused')
        inventory.click()
        if(!send.disabled)throw Error('inventory inherited question consent')
        enter('.ollamaAskConfirmation','INVENTORY '+address)
        if(send.disabled)throw Error('inventory confirmation refused')
        if(!inspect){
          click('.ollamaAskQuestionScope')
          if(!send.disabled)throw Error('question inherited inventory consent')
          enter('.ollamaAskConfirmation','ASK '+address)
        }
        click('.ollamaAskSend')
        await wait(()=>one('.ollamaAskResult')||one('.ollamaAskError'))
        if(inspect&&(!one('.ollamaAskSummary')||document.querySelectorAll('.ollamaAskInspection').length!==6))
          throw Error('missing step limit details '+document.querySelectorAll('.ollamaAskInspection').length+' '+one('.ollamaAskError')?.textContent)
        if(!inspect&&one('.ollamaAskText')?.textContent!=='A')throw Error('missing initial answer')
        const earlier=one('.ollamaAskResult')
        if(inventory.checked||typed.value)throw Error("spent inventory consent remained in the old form")
        click('.ollamaAskAgain')
        await wait(()=>one('.ollamaAskReview'))
        if(earlier.textContent||document.activeElement!==one('.ollamaAskCancel')||
          one('.ollamaAskInventory').checked||one('.ollamaAskConfirmation').value||
          one('.ollamaAskPrompt').value||!one('.ollamaAskSend').disabled)
          throw Error('new question retained the earlier exchange or consent')
        enter('.ollamaAskPrompt','another question')
        if(inspect){
          click('.ollamaAskDrives')
          enter('.ollamaAskConfirmation','DRIVES '+address)
          if(one('.ollamaAskSend').disabled)throw Error('drive access refused')
          click('.ollamaAskModels')
          if(one('.ollamaAskConfirmation').value||!one('.ollamaAskSend').disabled)
            throw Error('drive consent reused for models')
          enter('.ollamaAskConfirmation','INVENTORY '+address)
          if(!one('.ollamaAskSend').disabled)throw Error('broad phrase accepted for models')
        }
        enter('.ollamaAskConfirmation',(inspect?'MODELS ':'ASK ')+address)
        click('.ollamaAskSend')
        await wait(()=>one('.ollamaAskResult')||one('.ollamaAskError'))
        if(one('.ollamaAskSummary')||one('.ollamaAskText')?.textContent!==(inspect?'<b>only text</b>':'A')||one('.ollamaAskText b')||
          document.querySelectorAll('.ollamaAskInspection').length!==(inspect?1:0)||!one('.ollamaMemoryManage'))
          throw Error('unexpected Ask result')
      }
      click('.ollamaChat')
      if(privateResult?.textContent)throw Error('question result retained during chat review')
      const fresh=restartTest
      let answered=true
      for(let round=0;round<(fresh?2:1);round++){
        await wait(()=>one('.ollamaChatReview'),deadline)
        const reviewText=one('.ollamaChatReview').textContent
        if(document.activeElement!==one('.ollamaChatCancel')||!one('.ollamaChatStart').disabled||
          one('.ollamaChatConfirmation').value||!reviewText.includes(modelID)||!reviewText.includes(address))
          throw Error('expected a separate chat review without consent')
        enter('.ollamaChatConfirmation',address)
        click('.ollamaChatStart')
        await wait(()=>one('.ollamaConversation')&&!one('.ollamaPrompt').disabled,deadline)
        const prompt=publicModel?'What is the capital of France? Reply with just the city name.':
          round?'fresh question':'synthetic memory test'
        if(publicModel&&!one('.ollamaConversation').textContent.includes('In memory only'))throw Error('history enabled')
        if(fresh&&(!one('.ollamaNewChat').hidden||one('.ollamaPrompt').value||one('.ollamaTranscript').textContent||
          one('.ollamaUser')||one('.ollamaAssistant')))throw Error('new chat was not empty')
        enter('.ollamaPrompt',prompt)
        click('.ollamaSend')
        if(!one('.ollamaEndMemory').hidden||!one('.ollamaEndAsk').hidden||(fresh&&!one('.ollamaNewChat').hidden))
          throw Error('offered a session change while sending')
        await wait(()=>one('.ollamaAssistant')&&!one('.ollamaPrompt').disabled,deadline)
        const answer=one('.ollamaAssistant').textContent
        answered=answered&&(publicModel?/\\bParis\\b/i.test(answer):answer===expectedReply)
        if(one('.ollamaUser').textContent!==prompt||document.querySelectorAll('.ollamaAssistant').length!==1)
          throw Error('expected one exchange')
        const transcript=one('.ollamaTranscript')
        const draft=one('.ollamaPrompt')
        if(transcript.textContent.includes('hidden-sentinel')||one('.ollamaEndMemory').hidden||
          one('.ollamaEndAsk').hidden||one('.ollamaEndAsk').disabled||
          (fresh&&(one('.ollamaNewChat').hidden||one('.ollamaNewChat').disabled)))
          throw Error('invalid idle chat')
        enter('.ollamaPrompt','never send this draft')
        const restart=fresh&&round===0&&answered
        if(restart){
          click('.ollamaNewChat')
          await wait(()=>one('.ollamaChatReview'),deadline)
        }else if(fresh&&!publicModel){
          // The disposable listener owns this branch. No public model receives
          // an additional question or shares the previous conversation.
          const previous=one('.ollamaEndAsk')
          click('.ollamaEndAsk')
          await wait(()=>one('.ollamaAskReview'),deadline)
          if(draft.value||transcript.textContent||one('.ollamaPrompt,.ollamaTranscript')||
             one('dialog').textContent.includes(prompt)||one('dialog').textContent.includes(answer)||
             one('dialog').textContent.includes('never send this draft')||
             one('.ollamaAskPrompt').value||one('.ollamaAskConfirmation').value||
             !one('.ollamaAskQuestionScope').checked||!one('.ollamaAskSend').disabled||
             document.activeElement!==one('.ollamaAskCancel'))throw Error('chat retained in Ask')
          previous.click()
          enter('.ollamaAskPrompt','Separate sample')
          click('.askPreview')
          await wait(()=>one('.askPreviewNone'),deadline)
          enter('.ollamaAskConfirmation',address)
          if(!one('.ollamaAskSend').disabled)throw Error('chat consent reused')
          enter('.ollamaAskConfirmation','ASK '+address)
          click('.ollamaAskSend')
          await wait(()=>one('.ollamaAskResult')||one('.ollamaAskError'),deadline)
          if(one('.ollamaAskText')?.textContent!=='Separate answer'||one('.ollamaAskInspection'))
            throw Error('missing separate answer')
          if(estimateID){
            click('.ollamaAskAgain')
            await wait(()=>one('.ollamaAskEstimate'),deadline)
            if(!one('.ollamaAskQuestionScope').checked||one('.askEstimateChoice'))
              throw Error('automatic estimate access')
            enter('.ollamaAskPrompt','How large is the archive?')
            click('.ollamaAskEstimate')
            await wait(()=>one('.askEstimateChoice'),deadline)
            const row=one('.askEstimateRow')
            if(!row.textContent.includes(estimateID)||!row.textContent.includes('synthetic/input')||
               !row.textContent.includes('1'.repeat(40))||one('.askEstimateChoice').checked||
               !one('.askPreview').disabled)throw Error('missing estimate choice')
            click('.askEstimateChoice')
            enter('.ollamaAskConfirmation','ESTIMATE '+address)
            if(one('.ollamaAskSend').disabled)throw Error('estimate confirmation refused')
            enter('.ollamaAskPrompt','What was the download estimate?')
            if(one('.ollamaAskConfirmation').value||!one('.ollamaAskSend').disabled||
               one('.askEstimateChoice')?.checked)throw Error('retained estimate after edit')
            click('.askEstimateChoice')
            click('.askPreview')
            await wait(()=>one('.askPreviewAction'),deadline)
            if(document.querySelectorAll('.askPreviewAction').length!==1)throw Error('excess estimate access')
            enter('.ollamaAskConfirmation','INVENTORY '+address)
            if(!one('.ollamaAskSend').disabled)throw Error('accepted inventory for estimate')
            enter('.ollamaAskConfirmation','ESTIMATE '+address)
            click('.ollamaAskSend')
            await wait(()=>one('.ollamaAskResult')||one('.ollamaAskError'),deadline)
            if(one('.ollamaAskText')?.textContent!=='Estimate checked'||
               document.querySelectorAll('.ollamaAskInspection').length!==1||
               one('dialog').textContent.includes(estimateID))throw Error('missing estimate result')
          }
          click('.ollamaMemoryManage')
          await checkMemory()
        }else{
          click('.ollamaEndMemory')
          await checkMemory()
        }
        if(draft.value||transcript.textContent||one('.ollamaPrompt')||one('.ollamaTranscript')||
          one('dialog').textContent.includes(prompt)||one('dialog').textContent.includes('never send this draft')||
          (answer.length>1&&one('dialog').textContent.includes(answer)))throw Error('chat leaked into next review')
        if(!restart)break
      }
      confirm('UNLOAD')
      await expectResult(false)
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      if(!askAnswered||!answered)throw Error('unexpected model reply')
      """, arguments: ["storePath": CommandLine.arguments[3], "modelID": modelID, "journey": journey,
        "digest": pin?.digest ?? "", "pinnedSize": pin?.bytes ?? 0,
        "publicModel": publicModel, "importing": importing, "restartTest": restartTest, "estimateID": estimateID,
        "estimateBytes": ProcessInfo.processInfo.environment["RLQ_TEST_ESTIMATE_BYTES"] ?? "", "askQwen35": askQwen35, "inventoryTrial": inventoryTrial,
        "expectedReply": CommandLine.arguments[2] == "--ollama-live" ? "A" : "Synthetic reply"]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let lookup = publicModel ? ["discoverfolder", "ollamahints", "providercheck"] : ["discoverfolder", "providercheck"]
        var selection = importing
          ? ["providercheck", "ollamafolder", "ollamaimport", "approve", "providercheck"]
          : lookup + ["cancel"] + (publicModel && !inventoryTrial ? ["providercheck"] : []) + lookup
        if !publicModel && restartTest {
          selection += ["providerloaded", "cancel"] + lookup + ["providerloaded"]
        } else if publicModel && !importing && !inventoryTrial {
          selection.append("providerloaded")
        }
        let turn = ["ollamachat", "ollamaturn", "ollamaend"]
        let chats = inventoryTrial ? [] : (restartTest ? turn + turn : turn)
        let asks = askQwen35 ? ["askpreview", "ollamaask"] : (inventoryTrial
          ? ["askpreview", "ollamaask", "ollamaask"] : (publicModel ? [] : ["ollamaask", "ollamaask"]))
        let separateAsk = restartTest && !publicModel ? ["askpreview", "ollamaask"] : []
        let start = journey ? receiptSteps : (publicModel ? ["list", "runcheck"] : ["list"])
        let opening = start + selection + ["ollamamemory"]
        let estimateAsk = estimateID.isEmpty ? [] : ["askestimates", "askpreview", "ollamaask"]
        let expected = opening + asks + chats + separateAsk + estimateAsk + ["ollamamemory", "cancel"]
        guard host.process.terminationStatus == 0, picks == (importing ? 1 : (!publicModel && restartTest ? 3 : 2)),
          observedOperations == expected,
          !publicModel || !FileManager.default.fileExists(atPath: history)
        else { print(observedOperations); exit(10) }
        print(inventoryTrial ? "Native inventory answer, fresh question and unload passed" : "Ollama load, private turn, end and separate unload consent passed")
        exit(0)
    }
  }
  if CommandLine.arguments.count == 5, ["--ollama-memory", "--ollama-live", "--ollama-qwen", "--ollama-inventory", "--ollama-public"].contains(CommandLine.arguments[2]) || trialImports[CommandLine.arguments[2]] != nil {
    exerciseOllama(CommandLine.arguments[4])
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--ollama-chat" {
    // Wait for the test server to flush partial data before pressing Stop.
    // No reply text may appear until a clean stop and end of stream.
    let marker = URL(fileURLWithPath: CommandLine.arguments[0])
      .deletingLastPathComponent().appendingPathComponent("chat-stalled")
    func observeStall() {
      if FileManager.default.fileExists(atPath: marker.path) {
        web.evaluateJavaScript("window.syntheticChatStalled=true")
      } else {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { observeStall() }
      }
    }
    observeStall()
    check("""
      await wait(()=>one('.tile'))
      const enter=(selector,value)=>{
        const field=one(selector)
        field.value=value
        field.dispatchEvent(new Event('input'))
      }
      const openForm=async()=>{
        click('.cover')
        click('.providerCheck')
        await wait(()=>one('.providerSubmit'))
      }
      const compareCopy=async()=>{
        if(one('.providerEngine').value!=='ollama')throw Error('unexpected provider')
        click('.providerFolder')
        await wait(()=>one('.providerCandidate'))
        if(document.querySelectorAll('.providerCandidate').length!==1)throw Error('ambiguous provider fixture')
        click('.providerCandidate')
        await wait(()=>one('.providerResults'))
        if(!one('.providerMatch')||!one('.ollamaChat'))throw Error('matched tested provider required')
      }
      const mismatch=async()=>{
        enter('.providerTokens','768')
        await compareCopy()
        click('.providerLoaded')
        await wait(()=>one('.providerInquiry'))
        const sent=one('.providerConfirmation')
        if(sent.value||!one('.providerConfirm').disabled||
           !one('.providerInquiry').textContent.includes('768'))throw Error('wrong inventory review')
        enter('.providerConfirmation','127.0.0.1:11434')
        click('.providerConfirm')
        await wait(()=>one('.providerContextMismatch')&&one('.providerUseObserved'))
        const message=one('.providerContextMismatch').textContent
        if(sent.value||!message.includes('768')||!message.includes('512')||
           one('.providerInventoryMatch,.providerFollowup,.providerLoaded,.ollamaMemoryManage,.ollamaAsk,.ollamaChat'))
          throw Error('inventory mismatch retained provider access')
        click('.providerUseObserved')
        await wait(()=>one('.providerSubmit'))
        if(one('.providerTokens').value!=='512'||one('.providerEngine').value!=='ollama'||
           one('.providerMode').value!=='copy'||one('.providerConfirmation,.providerResults,.providerCandidate'))
          throw Error('reported context did not open a fresh comparison form')
      }
      let reviews=0
      const review=async()=>{
        if(reviews>0)enter('.providerTokens','512')
        await compareCopy()
        const address='127.0.0.1:11434'
        if(++reviews<=2){
          click('.providerLoaded')
          await wait(()=>one('.providerInquiry'))
          const sent=one('.providerConfirmation')
          if(sent.value||!one('.providerConfirm').disabled||!one('.providerInquiry').textContent.includes('512'))
            throw Error('inventory approval reused or context changed')
          enter('.providerConfirmation',address)
          click('.providerConfirm')
          await wait(()=>one('.providerInventoryMatch'))
          if(sent.value||!one('.providerFollowup')||!one('.ollamaMemoryManage')||!one('.ollamaAsk')||
             one('.providerLoaded')||one('.ollamaConversation'))throw Error('incorrect inventory transition')
        }
        click('.ollamaChat')
        await wait(()=>one('.ollamaChatReview'))
        if(one('.ollamaChatConfirmation').value)throw Error('inventory consent carried over')
        const text=one('.ollamaChatReview').textContent
        if(!text.includes(modelID)||!text.includes(address)||!text.includes('512')||
          !text.includes(storePath))throw Error('incomplete chat review')
        if(document.activeElement!==one('.ollamaChatCancel')||!one('.ollamaChatStart').disabled)
          throw Error('chat review must default to cancel')
        enter('.ollamaChatConfirmation',address+'0')
        if(!one('.ollamaChatStart').disabled)throw Error('wrong endpoint accepted')
        enter('.ollamaChatConfirmation',address)
        if(one('.ollamaChatStart').disabled)throw Error('correct endpoint refused')
      }
      const start=async()=>{
        await review()
        click('.ollamaChatStart')
        await wait(()=>one('.ollamaConversation')&&!one('.ollamaPrompt').disabled)
        if(!one('.ollamaSend').disabled||one('.ollamaPrompt').value||one('.ollamaTranscript').textContent)
          throw Error('new conversation retained an earlier turn')
      }
      const closeChat=async()=>{
        click('.ollamaClose')
        await wait(()=>!one('dialog[open]'))
        if(one('.ollamaPrompt')||one('.ollamaTranscript'))throw Error('conversation remained in document')
      }
      await openForm()
      await mismatch()
      await review()
      click('.ollamaChatCancel')
      await wait(()=>one('.providerSubmit'))
      await start()
      enter('.ollamaPrompt','draft never submitted')
      const draft=one('.ollamaPrompt')
      const draftLog=one('.ollamaTranscript')
      click('.ollamaClose')
      await wait(()=>one('dialog[open] .ollamaChatUncertain')&&one('.ollamaClose'))
      if(draft.value||draftLog.textContent||one('.ollamaPrompt,.ollamaTranscript,.ollamaChatEnded,.ollamaRecheck')||
         one('dialog').textContent.includes('draft never submitted')||
         !one('.ollamaChatUncertain').getClientRects().length)
        throw Error('unconfirmed cancellation hid the warning or retained chat text')
      await closeChat()
      await openForm()
      await start()
      if(one('.ollamaEndMemory').hidden)throw Error('idle chat cannot end before first turn')
      click('.ollamaEndMemory')
      await wait(()=>one('.ollamaMemoryReview'))
      if(document.activeElement!==one('.ollamaMemoryCancel')||!one('.ollamaMemoryApply').disabled)
        throw Error('idle chat approval carried over into memory review')
      click('.ollamaMemoryCancel')
      await wait(()=>!one('dialog[open]'))
      await openForm()
      await start()
      enter('.ollamaPrompt','   ')
      if(!one('.ollamaSend').disabled||!one('.ollamaChatError').textContent)
        throw Error('blank prompt accepted')
      const question='<i>hello</i>'
      const response='<b>sample</b> ✨ reply'
      const onDelta=window.ollamaDelta
      let delivered=0, early=false
      window.ollamaDelta=frame=>{
        const accepted=onDelta(frame)
        delivered++
        if(one('.ollamaAssistant')?.textContent)early=true
        return accepted
      }
      enter('.ollamaPrompt',question)
      click('.ollamaSend')
      await wait(()=>one('.ollamaAssistant')?.textContent===response&&!one('.ollamaPrompt').disabled)
      window.ollamaDelta=onDelta
      if(!delivered||early)throw Error('reply appeared before the final turn receipt')
      const transcript=one('.ollamaTranscript')
      if(one('.ollamaUser').textContent!==question||transcript.querySelector('b,i')||
         transcript.textContent.includes('hidden-sentinel'))throw Error('chat text was not rendered literally')
      enter('.ollamaPrompt','second test')
      click('.ollamaSend')
      await wait(()=>window.syntheticChatStalled&&document.querySelectorAll('.ollamaAssistant').length===2&&
        !one('.ollamaStop').hidden)
      if(document.querySelectorAll('.ollamaAssistant')[1].textContent)
        throw Error('unvalidated response was displayed')
      if(!one('.ollamaEndMemory').hidden||!one('.ollamaEndAsk').hidden)throw Error('cannot switch during stalled turn')
      one('.ollamaEndAsk').click()
      click('.ollamaStop')
      await wait(()=>one('.ollamaChatEnded'),100)
      if(one('.ollamaChatUncertain'))throw Error('confirmed stop was reported as uncertain')
      if(transcript.textContent||one('.ollamaPrompt'))throw Error('stopped conversation retained turns')
      click('.ollamaRecheck')
      await wait(()=>one('.providerSubmit'))
      if(one('.providerEngine').value!=='ollama'||one('.providerMode').value!=='copy'||
         one('.providerTokens').value!=='512'||!one('dialog').textContent.includes(modelID)||
         one('dialog').textContent.includes(storePath)||one('dialog').textContent.includes(question)||
         one('dialog').textContent.includes(response)||one('dialog').textContent.includes('second test')||
         one('.providerResults,.providerCandidate,.providerConfirmation,.ollamaMemoryManage,.ollamaChat,.ollamaPrompt'))
        throw Error('stopped chat retained data or skipped a fresh comparison')
      await compareCopy()
      click('.ollamaMemoryManage')
      await wait(()=>one('.ollamaMemoryReview'))
      if(one('.ollamaMemoryConfirmation').value||one('.ollamaUnload').checked||one('.ollamaLoad').checked||
         !one('.ollamaMemoryApply').disabled||document.activeElement!==one('.ollamaMemoryCancel'))
        throw Error('retired chat carried consent into memory review')
      click('.ollamaMemoryCancel')
      await wait(()=>one('.providerSubmit'))
      """, arguments: ["storePath": CommandLine.arguments[3], "modelID": CommandLine.arguments[4]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 6, lostChatAcknowledgement,
          observedOperations == ["list", "discoverfolder", "providercheck", "providerloaded",
            "discoverfolder", "providercheck", "providerloaded", "cancel",
            "discoverfolder", "providercheck", "providerloaded", "ollamachat", "cancel",
            "discoverfolder", "providercheck", "ollamachat", "ollamaend", "cancel",
            "discoverfolder", "providercheck", "ollamachat", "ollamaturn", "ollamaturn",
            "interrupt", "cancel", "discoverfolder", "providercheck", "cancel"]
        else { print(observedOperations); exit(10) }
        print("Ollama review, draft discard, private streaming and Stop passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--ollama-receipt" {
    guard host.process.executableURL == URL(fileURLWithPath: CommandLine.arguments[5]),
      host.process.arguments?.last == CommandLine.arguments[6]
    else { exit(10) }
    let recovery = ProcessInfo.processInfo.environment["RLQ_RECOVERY_TRIAL"] ?? ""
    let expired = ProcessInfo.processInfo.environment["RLQ_EXPIRED_TRIAL"] == "1"
    check("""
      await wait(()=>one('.tile'))
      click('.cover')
      click('.providerCheck')
      await wait(()=>one('.providerSubmit'))
      one('.providerTokens').value='512'
      click('.providerSubmit')
      await wait(()=>one('.ollamaImport'))
      click('.ollamaImport')
      await wait(()=>one('.ollamaReview'))
      const tag=one('.ollamaReview').textContent.match(/reliquary[/][0-9a-f-]{36}/)?.[0]
      if(!tag)throw Error('missing proposed tag')
      if(!Array.from(document.querySelectorAll('.ollamaReview .fact bdi')).some(v=>v.textContent==='512'))
        throw Error('missing reviewed context')
      const field=one('.ollamaConfirmation')
      field.value='127.0.0.1:11434'
      field.dispatchEvent(new Event('input'))
      click('.ollamaApprove')
      if(recovery){
        await wait(()=>one('.ollamaRecover'))
        if(!one('.ollamaImportError')||!one('dialog').textContent.includes(tag)||field.value)
          throw Error('missing interrupted tag or retained approval')
        const first=one('.ollamaRecover')
        first.click()
        await wait(()=>one('.ollamaRecover')&&!first.isConnected)
        click('.ollamaRecover')
        await wait(()=>one(recovery==='match'?'.ollamaRecoveryMatch':'.ollamaRecoveryUnknown'))
        if(!one('dialog').textContent.includes(tag)||one('.ollamaRecover,.ollamaContinue,.ollamaChat,.ollamaMemoryManage,.ollamaApprove,.ollamaImported'))
          throw Error('local comparison retained provider access')
        return true
      }
      await wait(()=>one('.ollamaImported'))
      if(!one('.ollamaImported').textContent.includes(tag)||!one('.ollamaContinue')||
        one('.ollamaChat')||one('.ollamaMemoryReview'))throw Error('receipt skipped separate memory review')
      click('.ollamaContinue')
      await wait(()=>one('.ollamaMemoryReview'))
      const text=one('.ollamaMemoryReview').textContent
      for(const value of [storePath,modelID,'512','127.0.0.1:11434','manifests/registry.ollama.ai/'+tag+'/latest']){
        if(!text.includes(value))throw Error('continued with a different model, store or context')
      }
      if(document.activeElement!==one('.ollamaMemoryCancel')||!one('.ollamaMemoryApply').disabled||
        one('.ollamaMemoryConfirmation').value||one('.ollamaLoad').checked||one('.ollamaUnload').checked)
        throw Error('import approval carried over into memory review')
      if(expired){
        if(!one('.ollamaMemoryReview .providerWindow')?.textContent.includes('five minutes'))
          throw Error('missing expiry warning')
        click('.ollamaLoad')
        const typed=one('.ollamaMemoryConfirmation')
        typed.value='LOAD 127.0.0.1:11434'
        typed.dispatchEvent(new Event('input'))
        click('.ollamaMemoryApply')
        await wait(()=>one('.providerExpired')&&one('.ollamaRecheck'))
        if(typed.value||one('.ollamaMemoryApply,.ollamaChat,.ollamaAsk,.ollamaLoaded'))
          throw Error('expired decision retained')
        click('.ollamaRecheck')
      }else click('.ollamaMemoryCancel')
      await wait(()=>one('.providerSubmit'))
      if(expired&&(one('.providerTokens').value!=='512'||one('.providerEngine').value!=='ollama'||
        one('dialog').textContent.includes(tag)||one('dialog').textContent.includes(storePath)))
        throw Error('wrong comparison after expiry')
      """, arguments: ["expired": expired, "recovery": recovery, "storePath": CommandLine.arguments[3], "modelID": CommandLine.arguments[4]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == (recovery.isEmpty ? 1 : 3),
          observedOperations == ["list", "providercheck", "ollamafolder", "ollamaimport", "approve"] +
            (expired ? ["providercheck", "ollamamemory", "cancel"] :
              recovery.isEmpty ? ["providercheck", "cancel"] : ["ollamarecover"])
        else { print(observedOperations); exit(10) }
        print(recovery.isEmpty ? "Synthetic Ollama receipt and separate memory consent passed" : "Interrupted tag check and picker cancellation passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--ollama-review" {
    check("""
      await wait(()=>one('.tile'))
      click('.cover')
      click('.providerCheck')
      await wait(()=>one('.providerSubmit'))
      if(one('.providerEngine').value!=='ollama')throw Error('unexpected provider')
      one('.providerTokens').value='512'
      click('.providerSubmit')
      await wait(()=>one('.providerResults'))
      if(!one('.ollamaImport'))throw Error('the tested Ollama CLI is required for import review')
      click('.ollamaImport')
      await wait(()=>one('.ollamaReview')&&one('.ollamaConfirmation'))
      const address='127.0.0.1:11434'
      const text=one('.ollamaReview').textContent
      for(const value of [modelID,storePath,digest,address,'reliquary/','0.35.1']){
        if(!text.includes(value))throw Error('incomplete Ollama review')
      }
      if(document.activeElement!==one('.ollamaCancel'))throw Error('Ollama review must default to cancel')
      click('dialog details summary')
      await wait(()=>one('dialog details pre'))
      const plan=JSON.parse(one('dialog details pre').textContent)
      if(plan.input.context!==512||
         !Array.from(document.querySelectorAll('.ollamaReview .fact bdi')).some(v=>v.textContent==='512'))
        throw Error('import context differs from estimate')
      const field=one('.ollamaConfirmation')
      const approve=one('.ollamaApprove')
      const type=value=>{field.value=value;field.dispatchEvent(new Event('input'))}
      if(field.value||!approve.disabled)throw Error('Ollama review must begin unconfirmed')
      for(const value of ['localhost:11434',address+' ',address+'0']){
        type(value)
        if(!approve.disabled)throw Error('incorrect Ollama endpoint accepted')
      }
      type(address)
      if(approve.disabled)throw Error('exact Ollama endpoint refused')
      click('.ollamaCancel')
      await wait(()=>one('.providerSubmit')&&!one('.ollamaReview'))
      const post=(op,context)=>window.webkit.messageHandlers.library.postMessage({
        op,drive:plan.vault_id,model:modelID,...(context===undefined?{}:{context})
      })
      for(const invalid of [undefined,'0','0512','+512','512 ','4294967296']){
        if((await post('ollamafolder',invalid)).error!=='INVALID_INPUT')
          throw Error('invalid context reached the picker')
      }
      for(const invalid of [undefined,'1024']){
        if((await post('ollamafolder','512')).result!==storePath)
          throw Error('missing disposable store')
        if((await post('ollamaimport',invalid)).error!=='INVALID_INPUT'||
           (await post('ollamaimport','512')).error!=='INVALID_INPUT')
          throw Error('missing, changed or replayed picker context accepted')
      }
      """, arguments: [
        "storePath": CommandLine.arguments[3], "modelID": CommandLine.arguments[4],
        "digest": CommandLine.arguments[5]
      ]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 3,
          observedOperations == ["list", "providercheck", "ollamafolder", "ollamaimport", "cancel",
            "ollamafolder", "ollamafolder"]
        else { print(observedOperations); exit(10) }
        print("Native Ollama store review, exact endpoint confirmation and cancellation passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, ["--provider-loaded", "--provider-direct"].contains(CommandLine.arguments[2]) {
    let direct = CommandLine.arguments[2] == "--provider-direct"
    #if arch(arm64)
    let askLM = true
    let base = URL(fileURLWithPath: CommandLine.arguments[0]).deletingLastPathComponent()
    func observeLMStall(_ number: Int) {
      let marker = base.appendingPathComponent(CommandLine.arguments[2] + "-stall-" + String(number))
      if FileManager.default.fileExists(atPath: marker.path) {
        web.evaluateJavaScript("window.syntheticLMStall=" + String(number))
        if number == 1 { observeLMStall(2) }
      } else {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { observeLMStall(number) }
      }
    }
    observeLMStall(1)
    #else
    let askLM = false
    #endif
    check("""
      await wait(()=>one('.tile'))
      click('.cover')
      click('.providerCheck')
      await wait(()=>one('.providerEngine'))
      const setField=(selector,value)=>{
        const field=one(selector)
        field.value=value
        field.dispatchEvent(new Event('input'))
        field.dispatchEvent(new Event('change'))
      }
      const address='127.0.0.1:1234'
      const steps=['cancel','mismatch','inventory']
      if(askLM)steps.push('back','send','stop','lost')
      for(const step of steps){
        const stall=step==='stop'?1:step==='lost'?2:0
        const mode=(step==='send'||stall) && direct?'connected':'copy'
        const tokens=step==='mismatch'?'512':'4096'
        if(!stall){
          setField('.providerEngine','lmstudio')
          setField('.providerMode',mode)
          setField('.providerTokens',tokens)
        }
        if(direct)click('.providerExactFolder')
        else{
          click('.providerFolder')
          await wait(()=>one('.providerCandidate'))
          if(document.querySelectorAll('.providerCandidate').length!==1)throw Error('ambiguous provider fixture')
          click('.providerCandidate')
        }
        await wait(()=>one('.providerLoaded'))
        if(!one('.providerMatch'))throw Error('offered inquiry before a weight match')
        if(!!one('.lmstudioAsk')!==askLM)throw Error('wrong LM Ask availability')
        if(step==='back' || step==='send' || stall){
          click('.lmstudioAsk')
          await wait(()=>one('.lmstudioAskReview'))
          if(direct && ['lm-library','undefined','publisher/trial'].some(s=>one('dialog').innerText.includes(s)))
            throw Error('unexpected model folder disclosure')
          const field=one('.ollamaAskConfirmation'), prompt=one('.ollamaAskPrompt')
          const send=one('.ollamaAskSend')
          if(!one('.lmstudioAskReview').innerText.includes('LM Link') ||
            !send.disabled || field.value || prompt.value || one('.ollamaAskInventory').checked)
            throw Error('missing disclosure or prefilled LM consent')
          setField('.ollamaAskPrompt','Sample question')
          setField('.ollamaAskConfirmation','ASK 127.0.0.1:11434')
          if(!send.disabled)throw Error('wrong address allowed')
          setField('.ollamaAskConfirmation','ASK '+address)
          if(send.disabled)throw Error('LM question not enabled')
          if(step==='back'){
            click('.ollamaAskInventory')
            if(field.value || !send.disabled)throw Error('inventory reused question consent')
            setField('.ollamaAskConfirmation','INVENTORY '+address)
            if(send.disabled)throw Error('inventory refused')
            click('.askPreview')
            await wait(()=>one('.askPreviewNone'))
            setField('.ollamaAskPrompt','Which models are saved?')
            if(field.value||!send.disabled||one('.askPreviewResult'))throw Error('stale preview or consent')
            click('.askPreview')
            await wait(()=>one('.askPreviewAction'))
            if(document.querySelectorAll('.askPreviewAction').length!==1||
               one('.askPreviewAction').textContent!=='List saved models'||
               !one('.askPreviewResult').innerText.includes('additional checks'))
              throw Error('missing first turn checks')
            click('.ollamaAskDrives')
            if(one('.askPreviewResult')||!send.disabled)throw Error('stale scope preview')
            click('.askPreview')
            await wait(()=>one('.askPreviewAction'))
            if(document.querySelectorAll('.askPreviewAction').length!==1||
               one('.askPreviewAction').textContent!=='Check drive space')throw Error('wrong narrow preview')
            click('.ollamaAskCancel')
            await wait(()=>one('.providerSubmit'))
          }else{
            click('.askPreview')
            await wait(()=>one('.askPreviewNone'))
            if(send.disabled||field.value!=='ASK '+address)throw Error('unchanged question lost confirmation')
            click('.ollamaAskSend')
            if(stall){
              await wait(()=>window.syntheticLMStall===stall && one('.ollamaAskStop'),180)
              if(field.value||prompt.value||one('.lmstudioRecheck'))throw Error('pending LM question retained data')
              click('.ollamaAskStop')
              await wait(()=>one('.lmstudioAskError'),120)
              if(one('.lmstudioAskResult,.ollamaAskAgain,.lmstudioAsk,.ollamaMemoryManage,.ollamaChat')||
                 ['Sample answer','Sample question','fixture-loaded-id'].some(x=>one('dialog').textContent.includes(x)))
                throw Error('interrupted LM question retained results or authority')
              if(step==='lost'){
                if(one('.lmstudioRecheck'))throw Error('unconfirmed LM stop offered a shortcut')
                continue
              }
            }else{
              await wait(()=>one('.lmstudioAskResult')||one('.ollamaAskError'))
              if(!one('.lmstudioAskResult')?.innerText.includes('Sample answer')||
                one('.ollamaAskAgain,.ollamaChat,.ollamaMemoryManage')||
                ['hidden-sentinel','fixture-loaded-id'].some(x=>one('dialog').innerText.includes(x)))
                throw Error('wrong LM result or retained provider authority')
            }
            const answer=one('.lmstudioAskResult')
            click('.lmstudioRecheck')
            await wait(()=>one('.providerSubmit'))
            if(answer?.textContent||one('.providerEngine').value!=='lmstudio'||
               one('.providerMode').value!==mode||one('.providerTokens').value!==tokens||
               !one('dialog').textContent.includes(modelID)||one('.providerExactFolder').closest('.workItem').hidden||
               one('.providerConfirmation,.providerCandidate,.providerLoaded,.lmstudioAsk,.ollamaAskPrompt')||
               ['Sample answer','Sample question','publisher/trial','lm-library'].some(x=>one('dialog').textContent.includes(x)))
              throw Error('new LM comparison lost settings or retained a previous selection')
          }
          if(field.value||prompt.value)throw Error('LM form data retained')
          continue
        }
        click('.providerLoaded')
        await wait(()=>one('.providerInquiry')&&one('.providerConfirmation'))
        const text=one('.providerInquiry').textContent
        if(!text.includes(modelID)||!text.includes(address)||!text.includes('GET /api/v1/models')||
          !text.replaceAll(',','').includes(tokens))throw Error('inquiry missing model, context or endpoint')
        if(document.activeElement!==one('.providerCancel'))throw Error('inquiry must default to cancel')
        if(!one('.providerConfirm').disabled||one('.providerConfirmation').value)
          throw Error('confirmation must start empty')
        if(step==='cancel'){
          click('.providerCancel')
          await wait(()=>one('.providerSubmit'))
          continue
        }
        setField('.providerConfirmation',address+'0')
        if(!one('.providerConfirm').disabled)throw Error('accepted incorrect endpoint')
        click('.providerConfirm')
        if(!one('.providerInquiry'))throw Error('submitted incorrect endpoint')
        setField('.providerConfirmation',address)
        if(one('.providerConfirm').disabled)throw Error('refused exact endpoint')
        click('.providerConfirm')
        if(step==='mismatch'){
          await wait(()=>one('.providerUseObserved'))
          const notice=one('.providerContextMismatch').textContent.replaceAll(',','')
          if(!notice.includes('LM Studio')||!notice.includes('4096')||
             one('.providerInventoryMatch,.lmstudioAsk,.providerFollowup'))throw Error('unsafe LM adjustment')
          click('.providerUseObserved')
          await wait(()=>one('.providerSubmit'))
          if(one('.providerTokens').value!=='4096'||one('.providerEngine').value!=='lmstudio'||
             one('.providerMode').value!=='copy'||one('.providerLoaded,.providerConfirmation,.lmstudioAsk'))
            throw Error('LM adjustment reused a confirmation or lost selection mode')
          continue
        }
        await wait(()=>one('.providerInventoryMatch'))
        if(one('.lmstudioAsk')||one('.providerFollowup')||one('.ollamaMemoryManage')||one('.ollamaAsk')||one('.ollamaChat'))
          throw Error('LM Studio inventory offered an Ollama operation')
        click('.providerAdjust')
        await wait(()=>one('.providerSubmit'))
      }
      """, arguments: ["modelID": CommandLine.arguments[4], "askLM": askLM, "direct": direct]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let compare = direct ? ["lmstudiofolder"] : ["discoverfolder", "providercheck"]
        var expected = ["list"] + compare + ["cancel"] + compare + ["providerloaded"]
        expected += compare + ["providerloaded"]
        if askLM {
          expected += compare + ["askpreview", "askpreview", "askpreview", "cancel"]
          expected += compare + ["askpreview", "lmstudioask"]
          for _ in 1...2 { expected += compare + ["askpreview", "lmstudioask", "interrupt", "cancel"] }
        }
        guard host.process.terminationStatus == 0, picks == (askLM ? 7 : 3), lostLMAcknowledgement == askLM,
          observedOperations == expected
        else { print(observedOperations); exit(10) }
        print("LM Studio inquiry cancellation, exact address confirmation and inventory match passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--provider-search" {
    guard ProcessInfo.processInfo.environment["RELIQUARY_OFFLINE"] == "1" else { exit(10) }
    let expected = CommandLine.arguments[5]
    if ["partial", "ambiguous"].contains(expected) {
      check("""
        await wait(()=>one('.tile'))
        const tile=Array.from(document.querySelectorAll('.tile')).find(t=>t.dataset.id===modelID)
        tile.querySelector('.cover').click()
        click('.providerCheck')
        await wait(()=>one('.providerQuickVerify'))
        for(const fromEstimate of [false,true]){
          if(fromEstimate){
            click('.providerAdjust')
            await wait(()=>one('.providerSubmit'))
            one('.providerTokens').value='512'
            one('.providerTokens').dispatchEvent(new Event('input'))
            click('.providerSubmit')
            await wait(()=>one('.providerFindCopy'))
            click('.providerFindCopy')
          }else click('.providerQuickVerify')
          await wait(()=>one('.providerHint'))
          if(document.querySelectorAll('.providerCandidate').length!==2||
             document.querySelectorAll('.providerHint').length!==count||
             one('.providerResults,.providerMatch,.ollamaChat,.ollamaMemoryManage'))
            throw Error('incomplete or ambiguous search did not preserve manual selection')
        }
        click('dialog .actions button')
        await wait(()=>!one('dialog').open)
        """, arguments: ["modelID": CommandLine.arguments[4], "count": expected == "partial" ? 1 : 2]) {
          try? host.input.fileHandleForWriting.close()
          host.process.waitUntilExit()
          guard host.process.terminationStatus == 0, picks == 2,
            observedOperations == ["list", "discoverfolder", "ollamahints",
              "providercheck", "discoverfolder", "ollamahints"]
          else { print(observedOperations); exit(10) }
          print("Manual selection required for \(expected) Ollama search")
          exit(0)
      }
      return
    }
    check("""
      await wait(()=>one('.tile'))
      const tiles=Array.from(document.querySelectorAll('.tile')).filter(tile=>tile.dataset.id===modelID)
      if(tiles.length!==1)throw Error('expected one provider comparison model')
      tiles[0].querySelector('.cover').click()
      click('.providerCheck')
      await wait(()=>one('.providerEngine'))
      if(one('.providerEngine').value!=='ollama')throw Error('unexpected provider')
      const name=tag.split(':')[0]
      const path='manifests/registry.ollama.ai/'+name+'/latest'
      const quickVisible=()=>!!one('.providerQuickVerify')?.getClientRects().length
      const chooseEngine=value=>{
        const field=one('.providerEngine')
        field.value=value
        field.dispatchEvent(new Event('input'))
        field.dispatchEvent(new Event('change'))
      }
      if(!quickVisible())throw Error('missing Ollama copy verification')
      chooseEngine('lmstudio')
      if(quickVisible())throw Error('Ollama shortcut visible for LM Studio')
      chooseEngine('ollama')
      if(!quickVisible())throw Error('Ollama shortcut not restored')
      one('.providerTokens').value='512'
      one('.providerTokens').dispatchEvent(new Event('input'))
      click('.providerQuickVerify')
      await wait(()=>one('.providerResults'))
      const quick=one('.providerResults').textContent
      if(!one('.providerMatch')||!quick.includes(modelID)||!quick.includes(storePath)||!quick.includes(path)||
        one('.providerLoaded,.ollamaImport,.ollamaChat,.ollamaMemoryManage,.ollamaAsk,.lmstudioAsk'))
        throw Error('incorrect offline verification of the sole matching import')
      click('.providerAdjust')
      await wait(()=>one('.providerFolder'))
      if(!quickVisible()||one('.providerEngine').value!=='ollama'||one('.providerTokens').value!=='512')
        throw Error('lost provider settings after quick verification')
      click('.providerSubmit')
      await wait(()=>one('.providerFindCopy'))
      if(one('.providerMatch,.providerCandidate,.providerHint,.ollamaImport'))
        throw Error('estimate performed a comparison without asking')
      click('.providerFindCopy')
      await wait(()=>one('.providerMatch'))
      if(one('.providerResults').textContent!==quick||
        !Array.from(document.querySelectorAll('.providerResults .fact bdi')).some(v=>v.textContent==='512')||
        one('.providerCandidate,.providerLoaded,.ollamaImport,.ollamaChat,.ollamaMemoryManage,.ollamaAsk,.lmstudioAsk'))
        throw Error('estimate did not verify the same copy and context offline')
      click('.providerAdjust')
      await wait(()=>one('.providerFolder'))
      click('.providerFolder')
      const candidates=()=>Array.from(document.querySelectorAll('.providerCandidate'))
      await wait(()=>one('.providerSearch')&&candidates().length===2)
      if(candidates()[0].textContent.includes(name)||!candidates()[1].textContent.includes(name))
        throw Error('matching provider must be the second candidate')
      if(one('.providerHint'))throw Error('provider hint shown before request')
      click('.providerHints')
      await wait(()=>one('.providerHint')&&candidates().length===2)
      const checkHint=index=>{
        const rows=candidates()
        const hint=one('.providerHint')
        if(document.querySelectorAll('.providerHint').length!==1||!rows[index].contains(hint)||
          !rows[index].textContent.includes(tag)||rows.some(row=>row.disabled||!row.getClientRects().length))
          throw Error('possible copy not promoted or other rows disabled')
      }
      checkHint(0)
      const search=value=>{
        const field=one('.providerSearch')
        field.value=value
        field.dispatchEvent(new Event('input'))
      }
      search('no-such-provider-tag')
      await wait(()=>!candidates().length&&one('.providerReset'))
      if(one('.providerHint'))throw Error('hint remained for a filtered candidate')
      click('.providerReset')
      await wait(()=>one('.providerSearch').value===''&&candidates().length===2)
      checkHint(0)
      search(tag)
      await wait(()=>candidates().length===1)
      checkHint(0)
      if(!one('.providerCandidate').textContent.includes(name)||!one('.providerCandidate').getClientRects().length)
        throw Error('filtered provider candidate missing')
      click('.providerCandidate')
      await wait(()=>one('.providerResults'))
      const result=one('.providerResults').textContent
      if(!one('.providerMatch')||!result.includes(modelID)||!result.includes(path)||
        one('.providerLoaded,.ollamaImport,.ollamaChat,.ollamaMemoryManage,.ollamaAsk,.lmstudioAsk'))
        throw Error('incorrect offline provider comparison after filtering')
      click('dialog .actions button')
      await wait(()=>!one('dialog').open)
      click('[data-page=sources]')
      click('.cacheTools button:nth-child(1)')
      click('dialog .actions button:nth-child(2)')
      await wait(()=>one('.providerSearch')&&document.querySelectorAll('dialog .candidate').length===2)
      if(one('.providerHints,.providerHint'))throw Error('provider hints available in Browse')
      search(name)
      if(document.querySelectorAll('dialog .candidate').length!==1||one('.providerHints,.providerHint'))
        throw Error('unexpected Browse filtering or provider hints')
      click('dialog .candidate')
      await wait(()=>one('dialog details')&&one('dialog .primary'))
      click('dialog details summary')
      click('dialog details details summary')
      await wait(()=>one('dialog details pre'))
      const plan=JSON.parse(one('dialog details pre').textContent)
      if(plan.input.kind!=='ollama'||plan.input.item!==path||plan.input.source!==storePath||
        plan.caller!=='desktop'||plan.execution!==false||plan.network!==false)
        throw Error('incorrect Browse plan')
      click('dialog .actions button')
      await wait(()=>!one('dialog').open)
      """, arguments: ["modelID": CommandLine.arguments[4], "tag": CommandLine.arguments[5],
                       "storePath": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 4,
          observedOperations == ["list", "discoverfolder", "ollamahints", "providercheck",
            "providercheck", "discoverfolder", "ollamahints", "providercheck",
            "discoverfolder", "ollamahints", "providercheck", "discoverfolder", "import", "cancel"]
        else { print(observedOperations); exit(10) }
        print("Offline provider search retained the selected manifest and original index")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--providers" {
    check("""
      await wait(()=>one('.tile'))
      click('.cover')
      const model=one('.tile').dataset.id
      const drive=one('dialog .identity').textContent.match(/[a-f0-9]{8}-[a-f0-9]{4}-7[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}/g)?.find(id=>id!==model)
      if(!drive||!model)throw Error('missing provider selection')
      click('.providerCheck')
      await wait(()=>one('.providerEngine'))
      const exactVisible=()=>!!one('.providerExactFolder')?.getClientRects().length
      if(exactVisible())throw Error('LM Studio model picker visible for Ollama')
      const setField=(selector,value)=>{
        one(selector).value=value
        one(selector).dispatchEvent(new Event('input'))
        one(selector).dispatchEvent(new Event('change'))
      }
      const adjust=async()=>{
        click('.providerAdjust')
        await wait(()=>one('.providerSubmit'))
      }
      const compare=async(expected,selector='.providerFolder')=>{
        click(selector)
        await wait(()=>one('.providerCandidate'))
        if(document.querySelectorAll('.providerCandidate').length!==1)throw Error('unexpected candidates')
        click('.providerCandidate')
        await wait(()=>one('.providerResults'))
        if(!one(expected)||!one('.providerCopyBytes')||one('.providerRequiresDrive'))
          throw Error('incorrect weight comparison '+one('.providerResults').textContent)
      }
      setField('.providerEngine','ollama')
      setField('.providerTokens','0')
      click('.providerSubmit')
      if(!one('.providerError')?.textContent)throw Error('invalid context accepted')
      setField('.providerTokens','512')
      click('.providerSubmit')
      await wait(()=>one('.providerResults'))
      if(!one('.providerCopyBytes')||one('.providerMatch')||one('.providerMismatch'))
        throw Error('estimated bytes confused with a comparison')
      if(!one('.providerFindCopy')||one('.ollamaImport,.ollamaChat,.ollamaMemoryManage'))
        throw Error('expected only local copy lookup offline')
      await compare('.providerMatch','.providerFindCopy')
      if(one('.providerFindCopy,.ollamaImport,.ollamaChat,.ollamaMemoryManage,.providerLoaded'))
        throw Error('offline match permitted provider access')
      await adjust()
      if(one('.providerTokens').value!=='512')throw Error('lost provider context')
      await compare('.providerMatch')
      await adjust()
      setField('.providerEngine','lmstudio')
      if(!exactVisible())throw Error('missing LM Studio model picker')
      setField('.providerMode','connected')
      click('.providerSubmit')
      await wait(()=>one('.providerResults'))
      if(!one('.providerRequiresDrive')||one('.providerFindCopy'))throw Error('invalid connected drive options')
      if(!one('.lmstudioPlacement')?.textContent.includes('reliquary/'))throw Error('missing repository')
      await adjust()
      setField('.providerMode','copy')
      await compare('.providerMismatch')
      const hashes=one('.lmstudioHashes')?.textContent.match(/[a-f0-9]{64}/g)
      if(hashes?.length!==2||hashes[0]===hashes[1]||one('.providerResults').textContent.includes('lm-library'))
        throw Error('incorrect LM Studio comparison details')
      await adjust()
      const pick=extra=>window.webkit.messageHandlers.library.postMessage({
        op:'lmstudiofolder',drive,model,mode:'copy',...extra
      })
      for(const extra of [{folder:'/forged'}, {path:'/forged'}, {context:'0'}, {context:'4294967296'}]){
        const rejected=await pick(extra).catch(error=>{
          if(!String(error).includes('INVALID_INPUT'))throw error
          return {error:'INVALID_INPUT'}
        })
        if(rejected.error!=='INVALID_INPUT')throw Error('invalid LM Studio folder request reached picker')
      }
      if((await pick({})).result!==false)throw Error('picker cancellation accepted a folder')
      if(!exactVisible()||one('.providerTokens').value!=='512'||one('.providerMode').value!=='copy')
        throw Error('lost comparison settings')
      click('.providerExactFolder')
      await wait(()=>one('.providerResults')||one('.providerCandidate')||one('.providerError')?.textContent)
      const direct=one('.lmstudioHashes')?.textContent.match(/[a-f0-9]{64}/g)
      if(!one('.providerMismatch')||one('.providerCandidate,.providerLoaded,.lmstudioAsk,.providerRequiresDrive')||
        direct?.join()!==hashes.join()||one('dialog').textContent.includes('lm-library')||
        !Array.from(one('.providerResults').querySelectorAll('.fact bdi')).some(v=>v.textContent==='512'))
        throw Error('direct LM Studio comparison changed the selection or disclosed a path')
      """) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 5,
          observedOperations == ["list", "providercheck", "discoverfolder", "providercheck",
            "discoverfolder", "providercheck", "providercheck", "discoverfolder", "providercheck",
            "lmstudiofolder"]
        else { print(observedOperations); exit(10) }
        print("Offline provider estimates, Ollama match and LM Studio library and direct comparisons passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--chat-import" {
    check("""
      await wait(()=>one('.title .primary'))
      click('.title .primary')
      await wait(()=>one('.chatFolderSource'))
      click('.chatFolderSource')
      await wait(()=>one('.chatFolderError'))
      click('dialog .actions button:first-child')
      await wait(()=>!one('dialog[open]'))
      for(const confirm of [false,true]){
        click('.chatFolderSource')
        await wait(()=>one('dialog[open] .chatFolderReview')&&one('dialog .primary'))
        if(!one('dialog').innerText.includes('local-chat'))throw Error('missing chat folder name')
        if(!confirm){
          click('dialog .actions button:first-child')
          await wait(()=>!one('dialog[open]'))
          continue
        }
        click('dialog .actions button:nth-child(2)')
        await wait(()=>one('dialog .rename'))
        one('dialog .rename').value='edited-chat'
        click('dialog .primary')
        await wait(()=>one('dialog[open] .chatFolderReview'))
        if(!one('dialog').innerText.includes('edited-chat'))throw Error('lost chat choice on edit')
        click('dialog .primary')
        await inspectReceipt(1,'edited-chat')
      }
      """) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 3,
          observedOperations == ["list", "save", "save", "cancel", "save", "save", "approve",
            "list", "inspect", "runcheck"]
        else { print(observedOperations); exit(10) }
        print("Chat folder selection, cancellation, import receipt, inspection and run preview passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--vault-chat-ui" {
    guard host.process.executableURL?.path == CommandLine.arguments[5] else { exit(10) }
    check("""
      await wait(()=>one('.tile'))
      const bridge=window.webkit.messageHandlers.library
      const ref='0193a000-1111-7000-8000-1111ccdd1234'
      const binding={id:ref,drive:'0193a000-1111-7000-8000-1111ccdd1235',model:modelID}
      for(const invalid of [
        {op:'vaultend', ...binding, approval:'true'},
        {op:'vaultturn', ...binding, prompt:' '},
        {op:'vaultturn', ...binding, prompt:'é'.repeat(4097)},
        {op:'vaultturn', ...binding, prompt:'secret', history:'true'},
        {op:'vaultchat', drive:binding.drive, model:modelID,key:publicKey,context:'512',
          version:'v1.10.0',inputs:'a'.repeat(64),manifest:'b'.repeat(64),approval:'yes'}
      ]){
        const reply=await bridge.postMessage(invalid)
        if(reply.error!=='INVALID_INPUT')throw Error('invalid fields forwarded')
      }
      await window.smokeServing(modelID,publicKey)
      await wait(()=>one('.reviewVaultChat'))
      click('.reviewVaultChat')
      await wait(()=>one('.runResults')&&one('.reviewVaultChat'))
      if(one('.ollamaPrompt'))throw Error('cancel exposed prompt')
      click('.reviewVaultChat')
      await wait(()=>one('.vaultChat .ollamaPrompt:enabled'))
      if(one('.ollamaEndMemory,.ollamaEndAsk')||one('dialog').textContent.includes(publicKey))throw Error('wrong chat controls')
      const prompt=one('.ollamaPrompt')
      const enter=text=>{prompt.value=text;prompt.dispatchEvent(new Event('input'))}
      for(const text of [' ', 'é'.repeat(4097), 'x'+String.fromCharCode(0x202e)]){
        enter(text)
        if(!one('.ollamaSend').disabled)throw Error('unsafe prompt')
      }
      for(const text of ['First question','Second question']){
        enter(text)
        click('.ollamaSend')
        await wait(()=>one('.vaultChat .ollamaTranscript[aria-busy="false"]'))
        if(prompt.value||one('.ollamaTranscript img')||
          !one('.ollamaTranscript').textContent.includes('<img src=x>'+text))throw Error('incorrect chat reply')
        if(text==='First question'&&(prompt.disabled||prompt.hidden))throw Error('premature chat limit')
      }
      const send=one('.ollamaSend')
      if(!prompt.disabled||!prompt.hidden||!send.hidden||!send.disabled||
        !one('.ollamaProgress').textContent.includes('size limit')||
        one('.ollamaTranscript').textContent.length<352000||
        !one('.ollamaTranscript').textContent.includes('First question'))throw Error('missing chat limit')
      enter('Must not send')
      if(!send.disabled)throw Error('chat limit bypass')
      send.click()
      click('.vaultChatEnd')
      await wait(()=>!one('dialog[open]'))
      if(one('.ollamaTranscript')||one('dialog').textContent.includes('question'))throw Error('retained chat')
      await window.smokeServing(modelID,publicKey)
      click('.reviewVaultChat')
      await wait(()=>one('.vaultChat .ollamaPrompt:enabled'))
      const last=one('.ollamaPrompt')
      if(last.value||one('.ollamaTranscript').textContent)throw Error('new chat inherited prior turns')
      const onDelta=window.ollamaDelta
      let delivered=0, early=false
      window.ollamaDelta=frame=>{
        const accepted=onDelta(frame)
        delivered++
        if(one('.ollamaAssistant')?.textContent)early=true
        return accepted
      }
      last.value='Rejected replay'
      last.dispatchEvent(new Event('input'))
      click('.ollamaSend')
      await wait(()=>one('.vaultChatUncertain'))
      window.ollamaDelta=onDelta
      if(!delivered||early)throw Error('uncommitted reply was exposed during replay')
      if(one('.ollamaTranscript')||one('dialog').textContent.includes('Rejected replay'))throw Error('replay leaked')
      """, arguments: ["modelID": CommandLine.arguments[3], "publicKey": CommandLine.arguments[4]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 0, observedOperations ==
          ["list","runcheck","vaultchat","vaultchat","vaultturn","vaultturn","vaultend",
           "runcheck","vaultchat","vaultturn","cancel"]
        else { print(observedOperations); exit(10) }
        print("Native vault chat cancellation, inert streaming, shutdown and replay checks passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, ["--signed-run", "--signed-run-cache"].contains(CommandLine.arguments[2]) {
    let copying = CommandLine.arguments[2] == "--signed-run-cache"
    if copying {
      let env = ProcessInfo.processInfo.environment
      guard dir.lastPathComponent.hasPrefix("run-cache-test-"), env["HOME"] == dir.path,
        env["RELIQUARY_HOME"] == dir.appendingPathComponent("state").path,
        env["RELIQUARY_OFFLINE"] == "1" else { exit(11) }
    }
    check("""
      await wait(()=>document.querySelectorAll('.tile').length===2)
      const tiles=Array.from(document.querySelectorAll('.tile'))
      const primary=tiles.find(row=>row.dataset.id===modelID)
      const secondID=tiles.find(row=>row.dataset.id!==modelID)?.dataset.id
      if(!primary||!secondID)throw Error('wrong signed run models')
      for(const extra of [{record:'true'},{hash:'a'.repeat(64)},{challenge:'a'.repeat(64)},{context:'4294967296'}]){
        const denial=await window.webkit.messageHandlers.library.postMessage({
          op:'diagnostic',drive:modelID,model:modelID,key:publicKey,context:'512',version:'v1.10.0',
          inputs:'a'.repeat(64),manifest:'b'.repeat(64),...extra})
        if(denial.error!=='INVALID_INPUT')throw Error('invalid native diagnostic fields forwarded')
      }
      for(const extra of [{serve:'true'},{port:'9000'},{client:'other'},{prompt:' '},{prompt:'é'.repeat(2049)},
                          {second:modelID},{second:''},{second:'small'},{second:secondID,hash:'a'.repeat(64)}]){
        const denial=await window.webkit.messageHandlers.library.postMessage({
          op:'servetext',drive:modelID,model:modelID,key:publicKey,context:'512',version:'v1.10.0',
          client:'codex',prompt:'fixture',inputs:'a'.repeat(64),manifest:'b'.repeat(64),...extra})
        if(denial.error!=='INVALID_INPUT')throw Error('invalid native serving fields forwarded')
      }
      primary.querySelector('.cover').click()
      click('.runCheck')
      await wait(()=>one('.runTokens'))
      for(const [tag,expected] of [['','v1.10.0'],['v1.9.0','v1.9.0'],['v0.0.1',null]]){
        one('.runTokens').value='512'
        one('.runRuntimeOptions').open=true
        one('.runKey').value=publicKey
        one('.runVersion').value=tag
        click('.runSubmit')
        await wait(()=>one('.runResults'))
        const report=one('.runResults').textContent
        const routes=one('.runResults .clientPreview')?.textContent
        if(!routes?.includes('http://127.0.0.1:8642/v1/') || !routes.includes('Claude Code') ||
           !routes.includes('Codex') || one('.clientPreview a'))
          throw Error('missing or actionable client preview')
        if(one('.reviewVaultChat')||one('.reviewDiagnostic')||one('.reviewServing')||!report.includes(modelID)||one('dialog').textContent.includes(publicKey))
          throw Error('incorrect signed report identity')
        if(expected){
          if(!report.includes(expected+' · macos-arm64-metal')||!report.includes('512')||
             !report.includes('Startup and isolation checks remain pending')||
             !one('.runtimeQualification')?.textContent.includes('The runtime can’t start.')||
             !report.includes(tag?'Checked the exact version':'Selected automatically'))
            throw Error('incorrect runtime selection')
          if(!one('.runProvider'))throw Error('unqualified runtime hid local app checks')
          if(!!one('.runCacheCopy')!==(tag==='v1.9.0'))throw Error('wrong copy offer')
          if(tag==='v1.9.0'){
            for(const approve of (copying?[false,true]:[false])){
              click('.runCacheCopy')
              await wait(()=>one('.approveEngineCache'))
              const review=one('dialog').textContent
              if(!review.includes(tag)||!review.includes('macos-arm64-metal')||review.includes(publicKey)||
                one('.cacheConfirmation,.previewCacheClear,.previewCacheFinish,.reviewDiagnostic,.runCacheRecheck'))
                throw Error('unexpected private copy review')
              if(!approve){
                click('.cancelEngineCache')
                await wait(()=>one('.runCacheCopy'))
                if(one('.engineCacheDone')||one('.runResults').textContent!==report)
                  throw Error('lost readiness after cancel')
                continue
              }
              click('.approveEngineCache')
              await wait(()=>one('.engineCacheDone')&&one('.runCacheRecheck'))
              if(one('.runResults')||one('.reviewDiagnostic'))throw Error('implicit recheck')
              click('.runCacheRecheck')
              await wait(()=>one('.runResults'))
              const fresh=one('.runResults').textContent
              if(!fresh.includes(modelID)||!fresh.includes(tag)||!fresh.includes('512')||
                !fresh.includes('Private cache')||!fresh.includes('The runtime can’t start.')||
                one('.runCacheCopy,.reviewDiagnostic,.reviewVaultChat,.reviewServing')||fresh.includes(publicKey))
                throw Error('cache approval changed execution privileges')
              click('.runAdjust')
              if(one('.runVersion').value!==tag||one('.runTokens').value!=='512'||
                one('.runKey').value!==publicKey)throw Error('lost pinned review')
              return
            }
          }
          click('.runAdjust')
          await wait(()=>one('.runTokens'))
        }else if(one('.runtimeQualification')||!report.includes('No eligible runtime matched v0.0.1')||report.includes('macos-arm64-metal'))
          throw Error('missing pin substituted')
      }
      await window.smokeServing(modelID, publicKey, 'diagnostic')
      await wait(()=>one('.reviewDiagnostic'))
      const summary=one('.runtimeCapabilities')?.textContent
      if(one('.reviewVaultChat') || one('.reviewServing') || !summary?.includes('Comparison task files') ||
         !summary.includes('Diagnostic test') || !summary.includes('Approved for this release') ||
         summary.split('Not approved').length!==5) throw Error('diagnostic approval leaked to another use')
      click('.runProvider')
      await wait(()=>one('.providerSubmit'))
      if(one('.providerTokens').value!=='512'||one('.runKey')||one('.reviewDiagnostic')||
         one('dialog').textContent.includes(publicKey))throw Error('unexpected runtime handoff')
      click('.providerSubmit')
      await wait(()=>one('.providerResults'))
      if(!one('.providerCopyBytes')||!one('.providerResults').textContent.includes(modelID)||
         one('.ollamaImport')||one('.providerLoaded')||one('.ollamaMemoryManage')||one('.ollamaChat')||
         one('dialog').textContent.includes(publicKey))throw Error('unexpected provider approval')
      await window.smokeServing(modelID, publicKey)
      await wait(()=>one('.reviewVaultChat'))
      if(one('.reviewServing')||one('.runProvider'))throw Error('private chat approval exposed another route')
      click('.reviewVaultChat')
      await wait(()=>one('.vaultChatUncertain'))
      if(one('.ollamaPrompt')||one('dialog').textContent.includes(publicKey))throw Error('unqualified chat')
      for(const [client,pair] of [['codex',false],['claude-code',false],['codex',true],['claude-code',true]]){
        await window.smokeServing(modelID, publicKey, client==='codex'?'codex':'claude_code')
        await wait(()=>one('.reviewServing'))
        if(one('.reviewVaultChat'))throw Error('client approval exposed vault chat')
        click('.reviewServing')
        const submit=one('.servingReview'), prompt=one('.servingPrompt'), picker=one('.servingClient')
        if(picker.options.length!==2||picker.options[1].value!==client)throw Error('unexpected approved clients')
        const other=one('.servingSecond')
        if(!submit.disabled||prompt.value||picker.value||!other||other.value||other.options.length!==2||
          other.options[1].value!==secondID||!other.options[1].textContent.includes(secondID)||
          !other.options[1].textContent.includes('small'))throw Error('unexpected initial selection')
        if(pair){
          other.value=secondID
          other.dispatchEvent(new Event('change'))
          if(!submit.disabled||other.value!==secondID||!one('dialog').textContent.includes('once to each model'))
            throw Error('missing comparison disclosure')
        }
        picker.value=client
        picker.dispatchEvent(new Event('change'))
        for(const text of [' ','é'.repeat(2049),'untrusted fixture question']){
          prompt.value=text
          prompt.dispatchEvent(new Event('input'))
          if(submit.disabled===text.startsWith('untrusted'))throw Error('prompt validation')
        }
        if(other.value!==(pair?secondID:''))throw Error('changed model selection')
        submit.click()
        await wait(()=>one('dialog').textContent.includes('SOURCE_RESTRICTED'))
        if(prompt.value || one('.servingAnswer') || one('dialog').textContent.includes('untrusted fixture'))
          throw Error('retained prompt or unsolicited answer')
      }
      """, arguments: ["modelID": CommandLine.arguments[3], "publicKey": CommandLine.arguments[4],
                       "copying": copying]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let reviewed = ["list", "runcheck", "runcheck", "runcheck", "cacheengine", "cancel"]
        if copying {
          guard host.process.terminationStatus == 0, picks == 0,
            observedOperations == reviewed + ["runcheck", "cacheengine", "approve", "runcheck"]
          else { print(observedOperations); exit(10) }
          print("Explicit runtime cache review and model recheck passed")
          exit(0)
        }
        guard host.process.terminationStatus == 0, picks == 0,
          observedOperations == reviewed + ["runcheck", "runcheck", "providercheck", "runcheck", "vaultchat", "cancel",
                                 "runcheck", "servetext", "runcheck", "servetext",
                                 "runcheck", "servetext", "runcheck", "servetext"]
        else { print(observedOperations); exit(10) }
        print("Signed runtime selection and refused single and paired client turns in the offline window passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--short-context" {
    let engine = CommandLine.arguments[4]
    guard ["ollama","lmstudio"].contains(engine),
      ProcessInfo.processInfo.environment["RELIQUARY_OFFLINE"] == "1" else { exit(10) }
    check("""
      await wait(()=>one('.tile'))
      if(one('.tile').dataset.id!==modelID)throw Error('wrong model')
      click('.cover')
      click('.providerCheck')
      const set=(selector,value)=>{
        const input=one(selector)
        input.value=value
        input.dispatchEvent(new Event(input.tagName==='SELECT'?'change':'input'))
      }
      const mode=engine==='lmstudio'?'connected':'copy'
      set('.providerEngine',engine)
      set('.providerMode',mode)
      set('.providerTokens','8192')
      click('.providerSubmit')
      await wait(()=>one('.providerMemoryFit'))
      if(one('.providerLoaded,.ollamaImport'))throw Error('oversized estimate allowed a service action')
      click('.providerMemoryFit')
      if(one('.tokens').value!=='8192'||one('.machine').value)throw Error('lost initial context')
      click('dialog .primary')
      await wait(()=>one('.checkShorterContext'))
      if(!one('.fitRow').textContent.includes(modelID))throw Error('wrong fit identity')
      click('dialog details summary')
      await wait(()=>one('dialog details pre'))
      const row=JSON.parse(one('dialog details pre').textContent).estimates.find(r=>r.chat_input==='declared')
      const next=row?.estimate?.shorter_context
      if(row?.model_id!==modelID||!Number.isInteger(next)||next<1||next>=8192)
        throw Error('invalid token suggestion')
      click('.checkShorterContext')
      if(one('.runTokens').value!==String(next)||one('.runKey').value||one('.runVersion').value||
        !one('dialog').textContent.includes(modelID))throw Error('wrong readiness form')
      // Leave headroom for changing available memory between independent checks.
      const reduced=String(Math.max(1,Math.floor(next/2)))
      set('.runTokens',reduced)
      click('.runSubmit')
      await wait(()=>one('.runProvider'))
      click('.runProvider')
      if(one('.providerTokens').value!==reduced||one('.providerMode').value!==mode||
        one('.providerEngine').value!==engine||one('.providerResults,.providerLoaded,.providerCandidate'))
        throw Error('unexpected provider handoff')
      click('.providerSubmit')
      await wait(()=>one('.providerCopyBytes'))
      if(one('.providerMemoryFit,.providerLoaded,.ollamaImport,.ollamaChat,.lmstudioAsk')||
        !one('.providerResults').textContent.includes(reduced))throw Error('incorrect reduced estimate')
      """, arguments: ["modelID": CommandLine.arguments[3], "engine": engine]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 0,
          observedOperations == ["list","providercheck","fit","runcheck","providercheck"]
        else { print(observedOperations); exit(10) }
        print("Shorter context and offline provider recheck passed", engine)
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--run-check" {
    check("""
      await wait(()=>one('.tile'))
      if(one('.tile').dataset.id!==modelID)throw Error('wrong run check model')
      click('.cover')
      click('.runCheck')
      await wait(()=>one('.runTokens'))
      const set=(selector,value)=>{
        one(selector).value=value
        one(selector).dispatchEvent(new Event('input'))
      }
      const invalid=selector=>{
        click('.runSubmit')
        if(!one('.runError')?.textContent || one(selector).getAttribute('aria-invalid')!=='true' ||
           one('.runResults'))throw Error('invalid run options accepted')
      }
      const review=async()=>{
        click('.runSubmit')
        await wait(()=>one('.runResults'))
        if(one('.runProvider,.runChatCopy') || one('.runStatus').textContent!=='Saved for preservation only.' ||
           !one('.runResults').textContent.includes(modelID) || one('dialog').textContent.includes(publicKey))
          throw Error('incorrect archive run report')
      }
      set('.runTokens','0')
      invalid('.runTokens')
      set('.runTokens','4294967296')
      invalid('.runTokens')
      set('.runTokens','')
      await review()
      click('.runAdjust')
      await wait(()=>one('.runTokens'))
      set('.runTokens','512')
      one('.runRuntimeOptions').open=true
      set('.runVersion','v1.2.3')
      invalid('.runKey')
      set('.runKey','incomplete')
      invalid('.runKey')
      set('.runKey',publicKey)
      set('.runVersion','latest')
      invalid('.runVersion')
      set('.runVersion','v1.2.3')
      await review()
      """, arguments: ["modelID": CommandLine.arguments[3], "publicKey": CommandLine.arguments[4]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 0,
          observedOperations == ["list", "runcheck", "runcheck"]
        else { print(observedOperations); exit(10) }
        print("Read-only offline run checks passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--tails" {
    check("""
      const expected=JSON.parse(expectedFiles)
      const inspect=async()=>{
        await wait(()=>one('.tile'))
        if(one('.tile').dataset.id!==modelID)throw Error('wrong recovery target')
        click('.cover')
        click('dialog .primary')
        await wait(()=>one('dialog[open] details'))
      }
      const review=async exporting=>{
        await inspect()
        if(!one('.exportTails') || !one('.discardTails'))throw Error('extra file actions missing')
        click(exporting?'.exportTails':'.discardTails')
        await wait(()=>one('.confirmAction'))
        const rows=Array.from(document.querySelectorAll('dialog .tailFile'),
          row=>Array.from(row.querySelectorAll('bdi'),item=>item.textContent))
        if(rows.length!==expected.length || !expected.every(file=>rows.some(values=>
            values.includes(file.path) && values.includes(String(file.size)) && values.includes(file.sha256))))
          throw Error('incomplete extra byte review')
        if(one('dialog').textContent.includes('private-sentinel'))throw Error('raw extra bytes displayed')
        if(!one('.confirmAction').disabled)throw Error('implicit recovery approval')
        if(exporting){
          if(one('.confirmation') || one('.tailConsent').checked)throw Error('implicit export consent')
          click('.tailConsent')
          if(one('.confirmAction').disabled)throw Error('export consent ignored')
          click('.tailConsent')
          if(!one('.confirmAction').disabled)throw Error('withdrawn export consent ignored')
          click('.tailConsent')
        }else{
          if(one('.tailConsent') || !one('dialog').innerText.includes(modelID))throw Error('missing discard target')
          const type=value=>{
            one('.confirmation').value=value
            one('.confirmation').dispatchEvent(new Event('input'))
          }
          type(modelID+'x')
          if(!one('.confirmAction').disabled)throw Error('wrong discard target')
          type(modelID)
        }
        if(one('.confirmAction').disabled)throw Error('valid recovery approval rejected')
      }
      for(const exporting of [true,false]){
        await review(exporting)
        click('dialog .actions button:first-child')
        await wait(()=>!one('dialog[open]'))
        await review(exporting)
        click('.confirmAction')
        await done()
      }
      await inspect()
      if(!one('dialog .success') || one('.exportTails') || one('.discardTails'))
        throw Error('model still needs extra byte recovery')
      """, arguments: ["modelID": CommandLine.arguments[3], "expectedFiles": CommandLine.arguments[5]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 2 else { exit(4) }
        print("Extra byte export and discard checks passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--rescue" {
    check("""
      const drives=JSON.parse(vaultIDs)
      const donor=id=>Array.from(document.querySelectorAll('.donorChoice')).find(box=>box.value===id)
      const chooseDestination=async()=>{
        const used=Array.from(document.querySelectorAll('.donorChoice:checked'),box=>box.value)
        click('.chooseSpare')
        await wait(()=>one('.spareChoice'))
        const options=Array.from(document.querySelectorAll('.spareChoice'))
        if(options.some(box=>box.value===drives.a || used.includes(box.value)))
          throw Error('source or donor offered as spare')
        const spare=options.find(box=>box.value===drives.d)
        if(!spare || spare.type!=='radio')throw Error('missing spare')
        if(one('.spareChoice:checked') || !one('.reviewRecovery').disabled)throw Error('implicit spare choice')
        spare.click()
        click('.reviewRecovery')
      }
      const review=async first=>{
        await wait(()=>one('.tile'))
        if(one('.tile').dataset.id!==modelID)throw Error('wrong rescue model')
        click('.cover')
        click('dialog .primary')
        await wait(()=>one('.recoverModel'))
        click('.recoverModel')
        await wait(()=>one('.donorChoice'))
        if(donor(drives.a) || one('.donorChoice:checked') || !one('.chooseSpare').disabled)
          throw Error('implicit donor choice')
        if(donor(drives.b)?.type!=='checkbox' || donor(drives.c)?.type!=='checkbox')
          throw Error('missing donor checkboxes')
        donor(drives.b).click()
        if(first){
          await chooseDestination()
          await wait(()=>one('.deficitWindow'))
          if(one('.deficitWindow bdi').textContent!=='1')throw Error('missing one-block deficit')
          click('.editDonors')
          await wait(()=>one('.donorChoice'))
          if(!donor(drives.b).checked || donor(drives.c).checked)throw Error('lost donor choice')
        }
        donor(drives.c).click()
        if(!donor(drives.d).disabled)throw Error('last spare can be selected as donor')
        await chooseDestination()
        await wait(()=>one('.donorFact') && !one('.spareChoice') && one('dialog .actions .primary'))
        const facts=Array.from(document.querySelectorAll('.donorFact'),row=>row.innerText)
        if(facts.length!==2 || !facts[0].includes(drives.b) || !facts[1].includes(drives.c))
          throw Error('incorrect reviewed donors')
        if(!one('dialog').innerText.includes(drives.d))throw Error('incorrect reviewed spare')
      }
      await review(true)
      click('dialog .actions button:first-child')
      await wait(()=>!one('dialog[open]'))
      await review(false)
      click('dialog .actions .primary')
      await wait(()=>one('dialog .rescueStats'))
      const stats=Array.from(document.querySelectorAll('.rescueStats bdi'),cell=>cell.textContent)
      if(stats.join('|')!=='19 MB|196.6 KB|2')throw Error('unexpected recovery receipt '+stats)
      await done()
      """, arguments: ["modelID": CommandLine.arguments[3], "vaultIDs": CommandLine.arguments[4]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0 else { exit(4) }
        print("Two-donor recovery to a spare vault passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--arrival" {
    check("""
      click('[data-page=drives]')
      Array.from(document.querySelectorAll('main button')).find(b=>b.innerText==='Open an existing vault').click()
      await wait(()=>one('dialog details')&&one('dialog .primary'))
      click('dialog .primary')
      await wait(()=>one('.registeredRecords'))
      click('.registeredRecords')
      await wait(()=>one('.recordReference'))
      click('dialog .primary')
      await wait(()=>one('dialog .success'))
      if(one('.findRecordModel')) throw Error('missing independent reference')
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      click('[data-page=drives]')
      click('.verifyRecords')
      one('.recordReference').value=digest
      click('dialog .primary')
      await wait(()=>one('.findRecordModel'))
      click('.findRecordModel')
      await wait(()=>one('.adoptReference'))
      if(!one('.adoptReference').readOnly || one('.adoptReference').value!==digest ||
        !one('dialog').textContent.includes(modelID))throw Error('wrong recovery handoff')
      click('.chooseAdopt')
      await wait(()=>one('.adoptConfirmation'))
      if(!one('.approveAdopt').disabled) throw Error('implicit trust')
      one('.adoptConfirmation').value=modelID
      one('.adoptConfirmation').dispatchEvent(new Event('input'))
      click('.approveAdopt')
      await wait(()=>one('.adoptReadiness'))
      click('.adoptReadiness')
      await wait(()=>one('.runSubmit'))
      if(!one('dialog').textContent.includes(modelID))throw Error('wrong readiness copy')
      click('.runSubmit')
      await wait(()=>one('.runStatus'))
      if(one('.runStatus').textContent!=='No runtime has been verified for this model.' ||
        one('.reviewVaultChat'))throw Error('unexpected readiness result')
      for(const confirmed of [false,true]){
        if(one('.adoptReference'))click('dialog .actions button') // Back to model details
        click('dialog .actions button')
        await wait(()=>!one('dialog[open]'))
        click('[data-page=drives]')
        click('.manageDrive')
        click('.drill')
        click('dialog .primary')
        await wait(()=>one('.drillSaveVault'))
        const rows=Array.from(document.querySelectorAll('.drillRow'))
        if(rows.length!==2)throw Error('expected both physical copies')
        const selected=rows.find(r=>r.textContent.includes(modelID)===confirmed)
        const link=selected.querySelector('.drillNext')
        if(!link)throw Error('missing drill follow-up')
        link.click()
        await wait(()=>one(confirmed?'.runSubmit':'.adoptReference'))
        if(one('dialog').textContent.includes(modelID)!==confirmed ||
          one('.adoptReference')?.value || one('.runKey')?.value)
          throw Error('wrong model or inherited credentials after drill')
      }
      """, arguments: ["modelID": CommandLine.arguments[5], "digest": CommandLine.arguments[6]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 4,
          observedOperations.filter({ $0 != "list" && $0 != "cancel" }) ==
            ["register", "approve", "verifyrecords", "verifyrecords", "adopt", "approve", "runcheck",
             "drill", "drill"]
        else { print(observedOperations); exit(10) }
        print("Fresh profile, matching recovery records and offline readiness passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--adopt" {
    let approving = CommandLine.arguments[3] == "approve"
    check("""
      const tile=()=>Array.from(document.querySelectorAll('.tile')).find(t=>t.dataset.id===modelID)
      const input=(field,value)=>{
        field.value=value
        field.dispatchEvent(new Event('input'))
      }
      await wait(()=>tile() && !one('dialog[open]'))
      tile().querySelector('.cover').click()
      await wait(()=>one('.adoptRecords'))
      if(one('.exportRecords'))throw Error('unexpected confirmed model before adoption')
      click('.adoptRecords')
      await wait(()=>one('.adoptReference'))
      if(one('.adoptReference').value)throw Error('pre-filled reference')
      input(one('.adoptReference'),digest.slice(1))
      click('.chooseAdopt')
      if(one('.adoptReference').getAttribute('aria-invalid')!=='true'||!one('.adoptError').textContent)
        throw Error('invalid adoption digest accepted')
      input(one('.adoptReference'),digest)
      const previous=one('.chooseAdopt')
      previous.click()
      await wait(()=>!previous.isConnected&&one('.chooseAdopt'))
      if(one('.adoptReference').value!==digest)throw Error('lost adoption reference on picker cancellation')
      click('.chooseAdopt')
      await wait(()=>one('.adoptReview')&&one('.adoptConfirmation'))
      if(![digest,modelID].every(value=>one('dialog').textContent.includes(value)))
        throw Error('adoption review missing independent evidence')
      const field=one('.adoptConfirmation')
      if(field.value||!one('.approveAdopt').disabled)throw Error('implicit adoption approval')
      for(const wrong of ['yes',digest,' '+modelID,modelID+' ']){
        input(field,wrong)
        if(!one('.approveAdopt').disabled)throw Error('inexact adoption approval')
      }
      input(field,modelID)
      if(one('.approveAdopt').disabled)throw Error('exact adoption confirmation refused')
      if(!approving){
        click('.cancelAdopt')
        await wait(()=>one('.adoptReference')&&!one('.adoptReview'))
        if(one('.adoptReference').value!==digest)throw Error('cancelled adoption lost reference')
      }else{
        const oldModel=tile()
        click('.approveAdopt')
        await wait(()=>one('.adopted'))
        if(!one('dialog').textContent.includes(modelID))throw Error('adoption receipt missing model')
        await done()
        await wait(()=>!oldModel.isConnected&&tile()&&!one('dialog[open]'))
        tile().querySelector('.cover').click()
        await wait(()=>one('.exportRecords'))
        if(one('.adoptRecords'))throw Error('confirmed model still offered adoption')
      }
      """, arguments: ["modelID": CommandLine.arguments[4], "digest": CommandLine.arguments[5],
                        "approving": approving]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 2,
          observedOperations.filter({ $0 == "adopt" }).count == 1,
          observedOperations.filter({ $0 == "approve" }).count == (approving ? 1 : 0),
          approving || observedOperations.contains("cancel")
        else { print(observedOperations); exit(10) }
        print("Independent record adoption passed", CommandLine.arguments[3])
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 9, CommandLine.arguments[2] == "--vault-evidence" {
    check("""
      click('[data-page=drives]')
      await wait(()=>one('.emergency'))
      if(one('.driveRow'))throw Error('vault inspection requires a fresh profile')
      const press=async selector=>{
        await wait(()=>one(selector) && !one(selector).disabled)
        click(selector)
      }
      const post=fields=>window.webkit.messageHandlers.library.postMessage(fields)
      const count=()=>document.querySelectorAll('.removeSealed').length
      const readOnly=()=>{
        const text=one('dialog').innerText
        if(!one('.vaultReadOnly')||!text.includes(digest)||!text.includes(modelID)||
            !text.includes('files/weights')||one('.pickOutput,.previewEmergency,.applyEmergency,.emergencyDone'))
          throw Error('missing damaged primary identity or restore action in vault inspection')
      }
      click('.emergency')
      await wait(()=>one('.emergencyHash'))
      const reference=one('.emergencyHash')
      if(reference.value)throw Error('pre-filled identity reference')
      reference.value=digest
      reference.dispatchEvent(new Event('input'))
      await press('.pickEvidence')
      await press('.pickVault')
      await press('.inspectVault')
      await wait(()=>one('.vaultReadOnly'))
      readOnly()
      for(const op of ['vaultinspect','vaulttrial']){
        for(const field of ['vault','evidence','donors','backups','folder']){
          const reply=await post({op,expected:digest,[field]:'injected'}).catch(error=>{
            if(String(error).includes('INVALID_INPUT'))return {error:'INVALID_INPUT'}
            throw error
          })
          if(reply.error!=='INVALID_INPUT')throw Error('accepted renderer selection')
        }
      }
      for(const fields of [{op:'emergencyPick',role:'folder'},{op:'emergency',expected:digest}]){
        if((await post(fields)).error!=='INVALID_INPUT')throw Error('accepted restore for vault')
      }
      await press('.addBackup')
      await wait(()=>count()===1)
      await press('.inspectDonors')
      await wait(()=>one('.donorCoverageWindow'))
      readOnly()
      if((await post({op:'emergencyPick',role:'donor'})).result!==''||count()!==1||
          !one('.donorCoverageWindow'))throw Error('cancel changed backup selection')
      await press('.addSealed')
      await wait(()=>count()===2)
      if(one('.donorCoverage'))throw Error('retained stale backup coverage')
      await press('.inspectDonors')
      await wait(()=>one('.donorCoverage'))
      if(one('.donorCoverageWindow')||!one('.donorCoverage').innerText.includes('Enough distinct blocks'))
        throw Error('combined donor coverage')
      readOnly()
      await press('.testRecovery')
      await wait(()=>one('.recoveryTest .recoveryTestPassed'))
      readOnly()
      await press('.removeSealed')
      await wait(()=>count()===1)
      if(one('.donorCoverage,.recoveryTest'))throw Error('retained stale mixed trial')
      await press('.testRecovery')
      await wait(()=>one('.recoveryTest .recoveryTestShort'))
      readOnly()
      await press('.removeSealed')
      await wait(()=>count()===0)
      if(one('.donorCoverage,.inspectDonors,.recoveryTest'))throw Error('stale donor controls')
      readOnly()
      """, arguments: ["digest": CommandLine.arguments[3], "modelID": CommandLine.arguments[4]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 5,
          observedOperations == [
            "list", "emergencyReset", "emergencyPick", "emergencyPick", "vaultinspect",
            "emergencyPick", "vaultinspect", "emergencyPick", "emergencyPick", "vaultinspect",
            "vaulttrial", "emergencyRemove", "vaulttrial", "emergencyRemove",
          ]
        else { exit(4) }
        print("Read-only vault recovery with mixed donors passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 8, CommandLine.arguments[2] == "--emergency" {
    check("""
      click('[data-page=drives]')
      await wait(()=>one('.emergency'))
      if(one('.driveRow'))throw Error('expected empty recovery profile')
      const rejectPaths=async op=>{
        const reply=await window.webkit.messageHandlers.library.postMessage({
          op,expected:digest,model:'injected-model',evidence:'injected-evidence',donors:'[]'
        })
        if(reply.error!=='INVALID_INPUT')throw Error('accepted renderer paths for '+op)
      }
      const press=async selector=>{
        await wait(()=>one(selector) && !one(selector).disabled)
        click(selector)
      }
      click('.emergency')
      await wait(()=>one('.emergencyHash'))
      const reference=one('.emergencyHash')
      if(reference.value)throw Error('pre-filled identity reference')
      await press('.pickEvidence')
      await press('.pickSealed')
      await press('.inspectSealed')
      if(reference.getAttribute('aria-invalid')!=='true')throw Error('missing identity reference accepted')
      reference.value=digest
      reference.dispatchEvent(new Event('input'))
      await rejectPaths('inspectsealed')
      await press('.inspectSealed')
      await wait(()=>one('.pickOutput') && one('dialog').innerText.includes(digest))
      if(!one('dialog').innerText.includes('files/weights') || !one('.previewEmergency').disabled)
        throw Error('missing damaged file or implicit destination')
      await rejectPaths('inspectdonors')
      await rejectPaths('testrecovery')
      await press('.testRecovery')
      await wait(()=>one('.recoveryTestShort'))
      if(!one('.previewEmergency').disabled||one('.applyEmergency'))throw Error('trial approved restoration')
      await press('.addSealed')
      await wait(()=>one('.removeSealed'))
      if(one('.recoveryTestShort'))throw Error('stale reconstruction result')
      await press('.inspectDonors')
      await wait(()=>one('.donorCoverage'))
      if(!one('.donorCoverage').innerText.includes('Enough distinct blocks')||
        !one('.previewEmergency').disabled||one('.applyEmergency')||
        !one('dialog').innerText.includes('files/weights'))throw Error('coverage changed primary status or destination')
      await press('.testRecovery')
      await wait(()=>one('.recoveryTestPassed'))
      if(!one('.previewEmergency').disabled||one('.applyEmergency')||
        !one('dialog').innerText.includes('files/weights'))throw Error('trial hid primary damage')
      await press('.removeSealed')
      await wait(()=>!one('.removeSealed'))
      if(one('.donorCoverage,.inspectDonors,.recoveryTestPassed'))throw Error('stale coverage')
      await press('.pickOutput')
      await wait(()=>one('.previewEmergency') && !one('.previewEmergency').disabled)
      await rejectPaths('emergency')
      await press('.previewEmergency')
      await wait(()=>one('.adjustEmergency'))
      if(!one('dialog').innerText.includes('Repair window 0') || one('dialog bdi')?.textContent!=='1')
        throw Error('wrong detached recovery deficit')
      await press('.adjustEmergency')
      await press('.addSealed')
      await wait(()=>one('.removeSealed'))
      for(const cancel of [true,false]){
        await press('.previewEmergency')
        await wait(()=>one('.applyEmergency'))
        const review=one('dialog').innerText
        if(!review.includes(digest) || !review.includes('Recovered model'))
          throw Error('detached restore review missing identity or destination')
        await press(cancel?'.cancelEmergency':'.applyEmergency')
      }
      await wait(()=>one('.emergencyDone'))
      """, arguments: ["digest": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 5 else { exit(4) }
        print("Detached recovery from independent evidence passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 6, ["--kits", "--remove-kit"].contains(CommandLine.arguments[2]) {
    let removing = CommandLine.arguments[2] == "--remove-kit"
    check("""
      const kit=JSON.parse(expectedKit)
      const press=async selector=>{
        await wait(()=>one(selector) && !one(selector).disabled)
        click(selector)
      }
      const enterKey=async()=>{
        await wait(()=>one('dialog[open] .kitKey'))
        const field=one('.kitKey')
        field.value=publicKey
        field.dispatchEvent(new Event('input'))
      }
      const checkTargets=()=>{
        const text=one('dialog').innerText
        for(const value of [kit.id,...kit.targets,...kit.missing]){
          if(!text.includes(value))throw Error('missing kit information '+value)
        }
      }
      click('[data-page=drives]')
      await press('.manageDrive')
      await press('.recoveryKits')
      await wait(()=>one('.addKit'))
      if(removing){
        for(const cancel of [true,false]){
          await press('.removeKit')
          await wait(()=>one('.kitKey'))
          if(one('.kitKey').value)throw Error('reused removal key')
          await enterKey()
          await press('.reviewKitRemoval')
          await wait(()=>one('.kitRemovalConfirm'))
          const review=one('dialog').innerText
          for(const value of [kit.id,kit.archive_sha256,'kit.json','kit.sig','kit.tar.gz'])
            if(!review.includes(value))throw Error('incomplete deletion scope')
          if(!one('.kitLast')||!one('.approveKitRemoval').disabled)throw Error('unsafe removal default')
          const typed=one('.kitRemovalConfirm')
          for(const value of [kit.id.slice(1),kit.id+' ',kit.id]){
            typed.value=value
            typed.dispatchEvent(new Event('input'))
            if(one('.approveKitRemoval').disabled===(value===kit.id))throw Error('confirmation mismatch')
          }
          await press(cancel?'.cancelKitRemoval':'.approveKitRemoval')
        }
        await wait(()=>one('.kitRemoved'))
        await press('.listKits')
        await wait(()=>one('.addKit'))
        if(one('.removeKit')||one('.verifyKit')||one('dialog').textContent.includes(kit.id))
          throw Error('removed kit still listed')
        return true
      }
      if(one('.verifyKit') || one('dialog').textContent.includes(kit.id))throw Error('expected empty kit list')
      click('.addKit')
      for(const cancel of [true,false]){
        await enterKey()
        await press('.chooseKit')
        await wait(()=>one('.approveKit'))
        checkTargets()
        if(!one('dialog').innerText.includes(publicKey))throw Error('missing kit verification key in review')
        await press(cancel?'.cancelKit':'.approveKit')
      }
      await wait(()=>one('.kitStored'))
      await press('.listKits')
      await wait(()=>one('.verifyKit'))
      if(!one('dialog').innerText.includes(kit.id) || one('.kitVerified'))
        throw Error('expected unverified stored kit')
      click('.verifyKit')
      await enterKey()
      await press('.checkKit')
      await wait(()=>one('.kitVerified'))
      checkTargets()
      if(!one('dialog').innerText.includes(kit.archive_sha256))throw Error('missing archive digest')
      """, arguments: ["publicKey": CommandLine.arguments[4], "expectedKit": CommandLine.arguments[5], "removing": removing]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == (removing ? 0 : 2) else { exit(4) }
        if removing {
          guard observedOperations == ["list","kits","removekit","cancel","kits","removekit","approve","kits"]
          else { print(observedOperations); exit(10) }
          print("Offline recovery kit removal and cancellation passed")
        } else {
          print("Offline recovery kit storage and verification passed")
        }
        exit(0)
    }
    return
  }
  let openRuntimes = """
    click('[data-page=drives]')
    await wait(()=>one('.manageDrive'))
    click('.manageDrive')
    await wait(()=>one('.runtimeInventory'))
    click('.runtimeInventory')
    await wait(()=>one('dialog[open] .runtimeOnline'))
    """
  if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--runtime" {
    check(openRuntimes + """

      const unchecked=one('dialog').innerText
      if(![version,target,'Unverified'].every(item=>unchecked.includes(item)) || unchecked.includes(digest))
        throw Error('unexpected unverified runtime details')
      if(!one('.runtimeOnline').disabled)throw Error('online release lookup enabled offline')
      click('.verifyRuntime')
      await wait(()=>one('.runtimeKey'))
      const enter=value=>{
        one('.runtimeKey').value=value
        one('.runtimeKey').dispatchEvent(new Event('input'))
        click('.checkRuntime')
      }
      enter('incomplete')
      if(!one('.runtimeError')?.textContent || one('.runtimeKey').getAttribute('aria-invalid')!=='true')
        throw Error('malformed runtime key accepted')
      enter(publicKey)
      await wait(()=>one('.runtimeChecked'))
      const report=one('dialog').innerText
      for(const item of [version,target,digest,'Unresolved','No programs were run.']){
        if(!report.includes(item))throw Error('runtime report missing '+item)
      }
      if(report.includes(publicKey) || one('.runtimeRelease'))throw Error('unexpected runtime disclosure')
      """, arguments: [
        "version": CommandLine.arguments[3], "target": CommandLine.arguments[4],
        "digest": CommandLine.arguments[5], "publicKey": CommandLine.arguments[6],
      ]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0,
          observedOperations.filter({ $0 == "engines" }).count == 2,
          !observedOperations.contains("checkengines")
        else { exit(10) }
        print("Offline runtime inventory and signature verification passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--runtime-plan" {
    check("""
      const {key,version,target,commit,signer,drive}=JSON.parse(runtime)
      const refuse=async fields=>{
        const reply=await window.webkit.messageHandlers.library.postMessage(fields).catch(error=>{
          if(!String(error).includes('INVALID_INPUT'))throw error
          return {error:'INVALID_INPUT'}
        })
        if(reply.error!=='INVALID_INPUT')throw Error('unexpected runtime grant for '+fields.op)
      }
      for(const extra of [{folder:sourcePath},{path:sourcePath},{selection:'../outside'}])
        await refuse({op:'runtimeplan',drive,mode,version,key,selection:target,size:'1GB',uses:'coding',priority:'backups',...extra})
      click('[data-page=sources]')
      click('.spacePlan')
      if(one('.spaceRuntimeMode').value!==''||one('.spaceTarget').value!=='')
        throw Error('unexpected runtime or destination by default')
      const fill=(selector,value)=>{
        const field=one(selector)
        field.value=value
        field.dispatchEvent(new Event('input'))
        field.dispatchEvent(new Event('change'))
        if(field.value!==value)throw Error('missing planner choice '+selector)
      }
      fill('.spaceRuntimeMode',mode)
      fill('.spaceSize','1')
      if(one('.spaceRuntimeSelection').value!=='standard')throw Error('wrong default bundle')
      fill('.spaceRuntimeSelection','extended')
      fill('.spaceRuntimeSelection',target)
      fill('.spaceRuntimeVersion','v1.2.3/invalid')
      fill('.spaceRuntimeKey',key)
      const calculate=()=>click('dialog .actions .primary')
      calculate()
      if(!one('.spaceRuntimeError')?.textContent)throw Error('invalid runtime version accepted')
      fill('.spaceRuntimeVersion',version)
      fill('.spaceRuntimeKey','incomplete')
      calculate()
      if(!one('.spaceRuntimeError')?.textContent)throw Error('invalid public key accepted')
      fill('.spaceRuntimeKey',key)
      const checkValues=()=>{
        if(one('.spaceRuntimeMode').value!==mode||one('.spaceSize').value!=='1'||
           one('.spaceRuntimeVersion').value!==version||one('.spaceRuntimeKey').value!==key||
           one('.spaceRuntimeSelection').value!==target)throw Error('changed planner settings')
      }
      if(mode==='folder'){
        const original=one('.spaceRuntimeMode')
        calculate()
        await wait(()=>one('.spaceRuntimeMode')&&one('.spaceRuntimeMode')!==original)
        checkValues()
      }
      calculate()
      await wait(()=>one('.spaceResult .spaceRuntimeResult'))
      const details=one('.spaceRuntimeResult').textContent
      for(const item of [version,target,commit,signer])
        if(!details.includes(item))throw Error('runtime plan missing '+item)
      if(details.includes(sourcePath))throw Error('planner media path disclosed')
      if(details.includes(key)||one('.confirmAction'))
        throw Error('unexpected disclosure or approval in read-only plan')
      if(!!one('.spaceRuntimeShortfall')!==(mode==='folder'))throw Error('wrong runtime shortfall')
      await refuse({op:'addengine',drive,version,key,selection:target})
      click('.editSpace')
      await wait(()=>one('.spaceRuntimeMode'))
      checkValues()
      """, arguments: ["runtime": CommandLine.arguments[4], "sourcePath": CommandLine.arguments[3],
                        "mode": CommandLine.arguments[5]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        let folder = CommandLine.arguments[5] == "folder"
        guard host.process.terminationStatus == 0, picks == (folder ? 2 : 0),
          observedOperations == (folder ? ["list", "runtimeplan", "runtimeplan"] : ["list", "runtimeplan"])
        else { print(observedOperations, picks); exit(10) }
        print("Offline runtime storage forecast and native selection checks passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--install-runtime" {
    let recovery = URL(fileURLWithPath: CommandLine.arguments[3]).deletingLastPathComponent()
      .appendingPathComponent("recovery-output")
    do {
      try FileManager.default.createDirectory(at: recovery, withIntermediateDirectories: false,
        attributes: [.posixPermissions: 0o700])
    } catch { exit(10) }
    check(openRuntimes + """

      const {key,version,target,commit,signer,assets,manifests,copy,peak}=JSON.parse(installation)
      if(!one('.runtimeOnline').disabled||!one('.fetchRuntime')?.disabled)
        throw Error('online runtime actions enabled during offline install')
      // This valid but absent drive stops the one authorized submission before
      // any network operation, even independently of the offline profile.
      const drive='019246fc-8dd0-7a40-8c0e-b878580cd080'
      const fields={key,version,drive,selection:target,resume:''}
      const kitTargets=['aarch64-apple-darwin','x86_64-apple-darwin','x86_64-pc-windows-msvc',
        'aarch64-unknown-linux-musl','x86_64-unknown-linux-musl']
      const requestFields=op=>op.startsWith('enginerecord')?{key,version,drive,digest:manifests[0]}:
        op==='conversionfolder'||op==='addconversion'?{key,version,drive,target:kitTargets[0]}:
        op.startsWith('engineexport')?{key,version,drive}:fields
      const post=(op,extra={})=>window.webkit.messageHandlers.library.postMessage({
        op,...requestFields(op),...extra})
      const refused=async(op,extra={})=>{
        const reply=await post(op,extra).catch(error=>{
          if(!String(error).includes('INVALID_INPUT'))throw error
          return {error:'INVALID_INPUT'}
        })
        if(reply.error!=='INVALID_INPUT')throw Error('unexpected native grant for '+op)
      }
      await refused('fetchfolders',{resume:'../outside'})
      await refused('fetchfolders',{output:outputPath})
      await refused('fetchengine')
      for(let step=0;step<2;step++){
        if((await post('fetchfolders')).result!==false)throw Error('picker cancellation ignored')
        await refused('fetchengine')
      }
      const chooseFetch=async()=>{
        const {result}=await post('fetchfolders')
        if(result?.folder!==sourcePath||result.output!==outputPath||result.signer!==signer)
          throw Error('wrong native runtime selection')
      }
      for(const extra of [{folder:sourcePath},{output:outputPath},{resume:'.fetch-'+drive+'.partial'}]){
        await chooseFetch()
        await refused('fetchengine',extra)
        await refused('fetchengine')
      }
      await chooseFetch()
      await window.webkit.messageHandlers.library.postMessage({op:'cancel'})
      await refused('fetchengine')
      await chooseFetch()
      if((await post('fetchengine')).error!=='NOT_FOUND')throw Error('matched grant did not reach drive check')
      await refused('fetchengine')
      click('.installRuntime')
      await wait(()=>one('.installSelection'))
      if(one('.installSelection').value!=='standard')throw Error('unexpected default runtime selection')
      for(const [selector,value] of [['.installVersion',version],['.installKey',key],['.installSelection',target]]){
        const field=one(selector)
        field.value=value
        field.dispatchEvent(new Event('input'))
        field.dispatchEvent(new Event('change'))
      }
      const review=async()=>{
        if(one('.installSelection').value!==target || one('.installVersion').value!==version ||
           one('.installKey').value!==key)throw Error('runtime form values changed')
        click('.chooseRuntime')
        await wait(()=>one('.approveRuntime'))
        const details=one('dialog').innerText
        for(const [selector,cost] of [['.runtimeCopyBytes',copy],['.runtimePeakBytes',peak]]){
          if(!one(selector)?.innerText.includes(String(cost)))throw Error('missing exact runtime cost '+selector)
        }
        for(const item of [key,version,target,commit,signer,...assets]){
          if(!details.includes(item))throw Error('missing runtime review detail '+item)
        }
      }
      await review()
      click('.cancelRuntime')
      await wait(()=>one('.chooseRuntime'))
      await review()
      click('.approveRuntime')
      await wait(()=>one('.runtimeStored'))
      click('.verifyInstalled')
      await wait(()=>one('.runtimeChecked'))
      const report=one('dialog').innerText
      for(const item of [version,target,commit,...manifests,'No programs were run.']){
        if(!report.includes(item))throw Error('missing installed runtime detail '+item)
      }
      if(report.includes(key))throw Error('runtime key retained in inventory')
      for(const digest of ['', 'a'.repeat(63), 'A'.repeat(64), 'g'.repeat(64), 'a'.repeat(64)+' '])
        await refused('enginerecordpicker',{digest})
      const forged={file:sourcePath+'/source.json'}
      await refused('enginerecordpicker',forged)
      await refused('enginerecordrepair')
      if((await post('enginerecordpicker')).result!==false)throw Error('record picker cancellation ignored')
      await refused('enginerecordrepair')
      const chooseRecord=async()=>{
        const reply=await post('enginerecordpicker')
        if(reply.result?.signer!==signer||Object.keys(reply.result).length!==1||JSON.stringify(reply).includes(sourcePath))
          throw Error('wrong signer or leaked record path')
      }
      for(const extra of [forged,{digest:'b'.repeat(64)},{version:'v9.9.9'},{drive:drive.slice(0,-1)+'1'},{key:'wrong'}]){
        await chooseRecord()
        await refused('enginerecordrepair',extra)
        await refused('enginerecordrepair')
      }
      await chooseRecord()
      await window.webkit.messageHandlers.library.postMessage({op:'cancel'})
      await refused('enginerecordrepair')
      await chooseRecord()
      if((await post('enginerecordrepair')).error!=='NOT_FOUND')throw Error('record grant did not reach drive check')
      await refused('enginerecordrepair')
      await refused('engineexportfolder',{version:'../outside'})
      await refused('engineexportfolder',{folder:recoveryPath})
      await refused('engineexport')
      if((await post('engineexportfolder')).result!==false)throw Error('export picker cancellation ignored')
      await refused('engineexport')
      const exportFolder=async()=>{
        const {result}=await post('engineexportfolder')
        if(result?.folder!==recoveryPath||result.signer!==signer)throw Error('wrong recovery picker result')
      }
      for(const extra of [{folder:recoveryPath},{version:'v9.9.9'},{drive:drive.slice(0,-1)+'1'},{key:'wrong'}]){
        await exportFolder()
        await refused('engineexport',extra)
        await refused('engineexport')
      }
      await exportFolder()
      await window.webkit.messageHandlers.library.postMessage({op:'cancel'})
      await refused('engineexport')
      click('.exportEngine')
      await wait(()=>one('.engineExportKey'))
      if(one('.engineExportKey').value!==key)throw Error('verified key missing from recovery form')
      click('.chooseEngineExport')
      await wait(()=>one('.approveEngineExport'))
      const exportReview=one('dialog').innerText
      for(const item of [version,signer,recoveryPath]){
        if(!exportReview.includes(item))throw Error('missing recovery export detail '+item)
      }
      await refused('engineexport')
      click('.cancelEngineExport')
      await wait(()=>one('.chooseEngineExport'))
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
      click('.manageDrive')
      await wait(()=>one('.runtimeInventory'))
      click('.runtimeInventory')
      await wait(()=>one('.verifyRuntime'))
      click('.verifyRuntime')
      await wait(()=>one('.runtimeKey'))
      one('.runtimeKey').value=key
      one('.runtimeKey').dispatchEvent(new Event('input'))
      click('.checkRuntime')
      await wait(()=>one('.runtimeChecked')&&one('.addConversion'))
      click('.addConversion')
      await wait(()=>one('.chooseConversion'))
      const selection=one('.conversionTarget')
      if(one('.conversionKey').value!==key||!kitTargets.every(id=>Array.from(selection.options).some(o=>o.value===id)))
        throw Error('missing conversion kit targets or verification key')
      selection.value=kitTargets[0]
      selection.dispatchEvent(new Event('change'))
      await one('.chooseConversion').onclick()
      if(!one('.chooseConversion')||one('.approveConversion')||one('.conversionKey').value!==key)
        throw Error('conversion picker cancellation lost the form')
      await refused('addconversion')
      for(const invalid of ['',target,'../outside','aarch64-pc-windows-msvc'])
        await refused('conversionfolder',{target:invalid})
      await refused('conversionfolder',{folder:sourcePath})
      const chooseKit=async target=>{
        const {result}=await post('conversionfolder',{target})
        if(result?.folder!==sourcePath||result.signer!==signer)throw Error('wrong conversion grant')
      }
      const changes=[{target:kitTargets[1]},{folder:sourcePath},{version:'v9.9.9'},
        {drive:drive.slice(0,-1)+'1'},{key:'wrong'}]
      for(const [index,id] of kitTargets.entries()){
        await chooseKit(id)
        await refused('addconversion',{target:id,...changes[index]})
        await refused('addconversion',{target:id})
      }
      await chooseKit(kitTargets[0])
      await window.webkit.messageHandlers.library.postMessage({op:'cancel'})
      await refused('addconversion')
      await chooseKit(kitTargets[0])
      if((await post('addconversion')).error!=='NOT_FOUND')throw Error('conversion grant did not reach drive check')
      await refused('addconversion')
      """, arguments: ["installation": CommandLine.arguments[4], "sourcePath": CommandLine.arguments[3],
        "outputPath": CommandLine.arguments[1], "recoveryPath": recovery.path]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 17, fetchMessages.count == 13, recordPicks == 8,
          observedOperations.filter({ $0 == "fetchengine" }).count == 1,
          observedOperations.filter({ $0 == "enginerecordrepair" }).count == 1,
          observedOperations.filter({ $0 == "engineexport" }).count == 1,
          observedOperations.filter({ $0 == "addconversion" }).count == 1,
          (try? FileManager.default.contentsOfDirectory(atPath: recovery.path)) == [],
          !observedOperations.contains("checkengines")
        else { exit(10) }
        print("Offline runtime installation, cancellation and verification passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--shrink-output" {
    check("""
      const {model,drive,digest,projected,matrixDigest,privateDigest,modelDigest}=JSON.parse(details)
      await wait(()=>one('.tile'))
      if(one('.tile').dataset.id!==model)throw Error('wrong parent model')
      const child='019246fc-8dd0-7a40-8c0e-b878580cd080'
      const fields={drive,model,on:'4GB',context:'512'}
      const post=(op,extra={})=>window.webkit.messageHandlers.library.postMessage({op,...fields,...extra})
      const refused=async(op,extra)=>{
        const reply=await post(op,extra).catch(error=>{
          if(!String(error).includes('INVALID_INPUT'))throw error
          return {error:'INVALID_INPUT'}
        })
        if(reply.error!=='INVALID_INPUT')throw Error('invalid output request accepted')
      }
      for(const extra of [{folder:privatePath},{file:privatePath},{output:privatePath},{model:'parent'},
        {drive:'../drive'},{child},{context:'0'},{context:'0512'}]){
        await refused('shrinkfolder',extra)
        await refused('shrinkmatrix',extra)
      }
      await refused('shrinkmatrix',{matrix:privatePath})
      const expected={model_sha256:modelDigest,imatrix_sha256:matrixDigest}
      for(const extra of [{model_sha256:modelDigest},{imatrix_sha256:matrixDigest},
        {...expected,model_sha256:modelDigest+'a'},{...expected,imatrix_sha256:'g'.repeat(64)}])
        await refused('shrinkmatrix',extra)
      await refused('shrinkfolder',expected)
      for(const extra of [{},{child:model},{child:'name'},{child,folder:privatePath},{child,context:'-1'}])
        await refused('shrinkderived',extra)
      if((await post('shrinkderived',{child})).error!=='NOT_FOUND')throw Error('unexpected missing child')
      click('.cover')
      await wait(()=>one('.shrinkCheck'))
      click('.shrinkCheck')
      one('.machine').value='3GB'
      one('.tokens').value=fields.context
      click('dialog .primary')
      await wait(()=>one('.shrinkLayoutBlocked'))
      if(one('.shrinkFolder')||one('.shrinkDerived')||!one('.shrinkTool')||!one('.shrinkMatrix'))
        throw Error('impossible layout should only block output checks')
      click('dialog .actions button:last-child')
      await wait(()=>one('.machine'))
      one('.machine').value=fields.on
      one('.tokens').value=fields.context
      click('dialog .primary')
      await wait(()=>one('.shrinkFolder')&&one('.shrinkDerived'))
      if(!one('.shrinkLayoutMinimum')||one('.shrinkLayoutBlocked'))throw Error('missing GGUF lower bound')
      click('.shrinkDerived')
      await wait(()=>one('.noShrinkChildren'))
      click('.backShrink')
      await wait(()=>one('.shrinkFolder'))
      await one('.shrinkFolder').onclick()
      if(!one('.shrinkFolder')||one('.shrinkOutput'))throw Error('cancelled folder check changed the view')
      click('.shrinkFolder')
      await wait(()=>one('.shrinkOutputError'))
      if(one('dialog').textContent.includes(privatePath))throw Error('path leaked on disconnection')
      click('.backShrink')
      await wait(()=>one('.shrinkFolder'))
      click('.shrinkFolder')
      await wait(()=>one('.shrinkOutput'))
      const report=one('dialog').innerText
      if(!report.includes(digest)||!report.includes(projected)||report.includes(privatePath))
        throw Error('incorrect candidate evidence')
      click('.backShrink')
      await wait(()=>one('.shrinkMatrix'))
      await one('.shrinkMatrix').onclick()
      if(!one('.shrinkMatrix')||one('.matrixResult'))throw Error('cancelled matrix check changed the view')
      click('.shrinkMatrix')
      await wait(()=>one('.matrixError'))
      if(one('dialog').textContent.includes(privatePath))throw Error('matrix path leaked on failure')
      click('.backShrink')
      await wait(()=>one('.shrinkMatrix'))
      click('.shrinkMatrix')
      await wait(()=>one('.matrixResult'))
      const matrixReport=one('dialog').textContent
      if(!one('.matrixPrivateCopy').textContent.includes(privateDigest)||privateDigest===matrixDigest)throw Error('missing private projection')
      if(!one('.matrixNoHashes')||one('.matrixMatchedHashes')||
        !one('.matrixResult').textContent.includes(matrixDigest)||!one('.matrixResult').textContent.includes(modelDigest)||
        matrixReport.includes(privatePath)||matrixReport.includes('secret-corpus'))throw Error('wrong matrix evidence or private metadata')
      click('.backShrink')
      await wait(()=>one('.matrixHashes'))
      if(one('.matrixHashes').open)throw Error('expected hashes should be optional')
      click('.matrixHashes summary')
      const setHash=(selector,value)=>{
        one(selector).value=value
        one(selector).dispatchEvent(new Event('input',{bubbles:true}))
      }
      setHash('.matrixModelHash',modelDigest.toUpperCase())
      click('.shrinkMatrix')
      if(one('.matrixFileHash').getAttribute('aria-invalid')!=='true'||!one('.matrixHashError').textContent)
        throw Error('missing expected matrix digest accepted')
      setHash('.matrixFileHash',matrixDigest+'0')
      click('.shrinkMatrix')
      if(one('.matrixFileHash').getAttribute('aria-invalid')!=='true')throw Error('truncated hash accepted')
      setHash('.matrixFileHash',digest)
      await one('.shrinkMatrix').onclick()
      if(!one('.matrixHashes').open||one('.matrixModelHash').value!==modelDigest||one('.matrixFileHash').value!==digest)
        throw Error('cancelled picker discarded expected hashes')
      click('.shrinkMatrix')
      await wait(()=>one('.matrixError'))
      if(!one('dialog').textContent.includes('PLAN_CHANGED')||one('.matrixMatchedHashes'))
        throw Error('wrong matrix digest accepted')
      click('.backShrink')
      await wait(()=>one('.matrixHashes'))
      if(!one('.matrixHashes').open||one('.matrixModelHash').value!==modelDigest||one('.matrixFileHash').value!==digest)
        throw Error('expected hashes lost after mismatch')
      setHash('.matrixFileHash',matrixDigest.toUpperCase())
      click('.shrinkMatrix')
      await wait(()=>one('.matrixMatchedHashes'))
      if(one('.matrixNoHashes')||!one('.matrixResult').textContent.includes(modelDigest)||
        !one('.matrixResult').textContent.includes(matrixDigest))throw Error('missing matching digests')
      click('.backShrink')
      await wait(()=>one('.shrinkFolder'))
      """, arguments: ["details": CommandLine.arguments[4], "privatePath": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 9,
          observedOperations.filter({ $0 == "shrinkmatrix" }).count == 4,
          observedOperations.filter({ $0 == "shrinkfolder" }).count == 2,
          observedOperations.filter({ $0 == "shrinkderived" }).count == 1,
          observedOperations.contains("shrinkchildren"), !observedOperations.contains("approve")
        else { print(observedOperations); exit(10) }
        print("Offline GGUF output and matrix reviews, hash comparison, cancellation and missing folders passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--quantizer-cache" {
    check("""
      const {key,model,version,target,cached,modelDigest,matrixDigest}=JSON.parse(details)
      await wait(()=>one('.tile'))
      if(one('.tile').dataset.id!==model)throw Error('wrong original')
      click('.cover')
      await wait(()=>one('.shrinkCheck'))
      click('.shrinkCheck')
      one('.machine').value='4GB'
      one('.tokens').value='512'
      click('dialog .primary')
      await wait(()=>one('.shrinkTool'))
      click('.shrinkTool')
      await wait(()=>one('.toolSelection'))
      const select=one('.toolSelection')
      select.selectedIndex=1
      select.dispatchEvent(new Event('change'))
      one('.toolKey').value=key
      one('.toolKey').dispatchEvent(new Event('input'))
      click('.checkShrinkTool')
      await wait(()=>one('.quantizerCacheManage'))
      const approval=one('.quantizerQualification').innerText
      if(!approval.includes('Reliquary AI has no independently approved quantizer build for this release and platform.'))
        throw Error('missing independent approval warning')
      const staging=one('.quantizerStaging').innerText
      if(!staging.includes('Required bundled libraries')||!staging.includes('Temporary private space for startup files'))
        throw Error(staging)
      const result=one('.quantizerCache').innerText
      if(!result.includes(cached?'Private copy verified':'No private copy on this Mac')||
         result.includes('Space for a private copy')===cached)throw Error(result)
      if(cached){
        click('.sizeReview')
        click('.chooseSizeMatrix')
        if(!one('.sizeModelHash[aria-invalid=true]'))throw Error('missing digest accepted')
        one('.sizeModelHash').value=modelDigest
        one('.sizeMatrixHash').value=matrixDigest
        click('.chooseSizeMatrix')
        await wait(()=>one('.chooseSizeMatrix')&&!one('.chooseSizeMatrix').disabled)
        click('.chooseSizeMatrix')
        await wait(()=>one('.sizePlan'))
        const review=one('.sizePlan').textContent
        if(!review.includes(modelDigest)||!review.includes(matrixDigest)||one('.sizeApprove')||
           !one('.sizeStatus').textContent.includes('no independently approved quantizer'))throw Error(review)
        const forged=await window.webkit.messageHandlers.library.postMessage({op:'sizeapprove',model})
        if(forged.error!=='INVALID_INPUT')throw Error('unexpected sizing authority')
        click('.sizeBack')
        click('dialog .actions button:first-child')
        await wait(()=>one('.convertReview'))
        click('.convertReview')
        click('.chooseConvertMatrix')
        if(!one('.convertModelHash[aria-invalid=true]'))throw Error('missing conversion digest accepted')
        one('.convertModelHash').value=modelDigest
        one('.convertMatrixHash').value=matrixDigest
        click('.chooseConvertMatrix')
        await wait(()=>one('.chooseConvertMatrix')&&!one('.chooseConvertMatrix').disabled)
        click('.chooseConvertMatrix')
        await wait(()=>one('.convertPlan'))
        const conversion=one('.convertPlan').textContent
        if(!conversion.includes(modelDigest)||!conversion.includes(matrixDigest)||one('.convertApprove')||
           !one('.convertStatus').textContent.includes('no independently approved quantizer'))throw Error(conversion)
        const fake=await window.webkit.messageHandlers.library.postMessage(
          {op:'convertapprove',model,confirmation:modelDigest})
        if(fake.error!=='INVALID_INPUT')throw Error('unexpected conversion authority')
        click('.convertBack')
        click('dialog .actions button:first-child')
        await wait(()=>one('.quantizerCacheManage'))
      }
      click('.quantizerCacheManage')
      await wait(()=>one('.engineCacheTarget'))
      const picker=one('.engineCacheTarget')
      if(picker.options.length!==1||picker.value!==target||one('.engineCacheKey').value!==key||
        !one('dialog').innerText.includes(version))throw Error('wrong cache selection')
      // Presentation only. No tool has been approved or invoked.
      if(cached){
        window.smokeConversion(null)
        if(!one('.convertRefresh')||one('dialog').innerText.includes('reuse verified progress'))
          throw Error('misleading conversion retry')
        click('.convertRefresh')
        await wait(()=>!one('dialog[open]') && one('.tile'))
        window.smokeConversion(false)
        if(!one('.convertReceipt')?.innerText.includes(model))throw Error('missing reused copy')
        const old=one('.tile')
        click('.convertDone')
        await wait(()=>!old.isConnected && !one('dialog[open]'))
        if(one('.tile'))throw Error('closing the receipt lost the filters')
        window.smokeConversion(true, true)
        click('.openSaved')
        await wait(()=>one('dialog .error'))
        if(one('.inspectSaved')||!one('dialog').innerText.includes('PLAN_CHANGED'))
          throw Error('opened the wrong content')
        window.smokeConversion(true)
        const open=one('.openSaved')
        open.click()
        await wait(()=>one('dialog[open] .inspectSaved'))
        if(!one('dialog .identity')?.textContent.includes(model)||one('.tile')?.dataset.id!==model)
          throw Error('open did not reveal the matching saved copy')
        open.click()
      }
      """, arguments: ["details": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == (ProcessInfo.processInfo.environment["RLQ_TEST_MATRIX"] == nil ? 0 : 4),
          observedOperations.filter({ $0 == "sizereview" }).count == picks / 4,
          observedOperations.filter({ $0 == "convertreview" }).count == picks / 4,
          !observedOperations.contains("convertapprove"),
          !observedOperations.contains("sizeapprove"),
          observedOperations.filter({ $0 == "shrinktool" }).count == 1,
          !observedOperations.contains("approve")
        else { print(observedOperations); exit(10) }
        print("Offline quantizer private cache and independent approval warning passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--shrink-tool" {
    check("""
      const {model,drive,version,target,key,signer,digest,source,python}=JSON.parse(details)
      await wait(()=>one('.tile'))
      if(one('.tile').dataset.id!==model)throw Error('wrong Safetensors original')
      const fields={op:'shrinktool',drive,model,version,target,key,tool:'conversion'}
      for(const extra of [{key:'invalid'},{tool:'execute'},{context:'0'},{context:'0512'},
        {target:'../outside'},{tool:'quantizer'},{output:'injected'},{signer}]){
        const reply=await window.webkit.messageHandlers.library.postMessage({...fields,...extra})
        if(reply.error!=='INVALID_INPUT')throw Error('invalid tool fields forwarded')
      }
      click('.cover')
      await wait(()=>one('.shrinkCheck'))
      click('.shrinkCheck')
      one('.machine').value='32GB Mac'
      one('.tokens').value='512'
      click('dialog .primary')
      await wait(()=>one('.shrinkTool'))
      click('.shrinkTool')
      await wait(()=>one('.toolSelection'))
      const select=one('.toolSelection')
      if(!one('.checkShrinkTool').disabled||select.selectedIndex!==0||select.options.length!==2)
        throw Error('expected explicit tool choice')
      select.selectedIndex=1
      select.dispatchEvent(new Event('change'))
      one('.toolKey').value=key
      one('.toolKey').dispatchEvent(new Event('input'))
      click('.checkShrinkTool')
      await wait(()=>one('.shrinkToolResult'))
      const report=one('dialog').innerText
      for(const fact of [version,target,signer,digest,source,python]){
        if(!report.includes(fact))throw Error('missing signed tool evidence '+fact)
      }
      if(report.includes(key))throw Error('tool key leaked in result')
      click('.adjustShrinkTool')
      await wait(()=>one('.toolSelection'))
      """, arguments: ["details": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 0,
          observedOperations.filter({ $0 == "shrinktool" }).count == 1,
          observedOperations.contains("shrink"), observedOperations.contains("engines"),
          !observedOperations.contains("approve"), !observedOperations.contains("checkengines")
        else { print(observedOperations); exit(10) }
        print("Offline Safetensors conversion tool review passed")
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--conversion" {
    check(openRuntimes + """

      const {key,target,digest,signer,version}=JSON.parse(details)
      click('.addConversion')
      await wait(()=>one('.chooseConversion'))
      one('.conversionKey').value=key
      one('.conversionTarget').value=target
      click('.chooseConversion')
      await wait(()=>one('.approveConversion'))
      if(document.querySelectorAll('.conversionFile').length!==8 ||
         ![version,target,digest,signer].every(x=>one('dialog').innerText.includes(x)))
        throw Error('missing kit review details')
      if(choice==='cancel'){
        click('.cancelConversion')
        await wait(()=>one('.chooseConversion'))
      }else{
        if(choice!=='approve')throw Error('unexpected choice')
        click('.approveConversion')
        await wait(()=>one('.conversionStored'))
        click('.verifyConversion')
        await wait(()=>one('.conversionKit'))
        if(!one('.conversionKit').innerText.includes(digest))throw Error('missing verified kit')
      }
      """, arguments: ["details": CommandLine.arguments[4], "choice": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 1,
          observedOperations.filter({ $0 == "approve" }).count == (CommandLine.arguments[3] == "approve" ? 1 : 0),
          !observedOperations.contains("checkengines") else { exit(10) }
        print("Offline conversion kit passed", CommandLine.arguments[3])
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--repair-runtime" {
    check(openRuntimes + """

      const {key,version,target,commit,manifests,digest}=JSON.parse(installation)
      if(!one('.runtimeOnline').disabled || !one('dialog').innerText.includes(version))
        throw Error('expected installed offline runtime')
      click('.repairEngine')
      await wait(()=>one('.repairKey'))
      click('.externalRepair')
      await wait(()=>one('.repairDigest'))
      one('.repairKey').value=key
      one('.repairKey').dispatchEvent(new Event('input'))
      one('.repairDigest').value='too short'
      one('.repairDigest').dispatchEvent(new Event('input'))
      click('.chooseRepairRecords')
      await wait(()=>one('.repairDigest')?.getAttribute('aria-invalid')==='true')
      if(digest){
        one('.repairDigest').value=digest
        one('.repairDigest').dispatchEvent(new Event('input'))
        click('.chooseRepairRecords')
      }else{
        click('.localRepair')
        await wait(()=>one('.reviewEngineRepair')&&!one('.repairDigest'))
        one('.repairKey').value=key
        one('.repairKey').dispatchEvent(new Event('input'))
        click('.reviewEngineRepair')
      }
      await wait(()=>one('.approveEngineRepair'))
      const review=one('dialog').innerText
      if(digest && (!review.includes(digest)||!review.includes('this repair only')))throw Error('missing one-use review')
      for(const item of [version,target,...manifests]){
        if(!review.includes(item))throw Error('missing runtime repair detail '+item)
      }
      if(choice==='cancel'){
        click('.cancelEngineRepair')
        await wait(()=>one('.repairKey') && !one('.approveEngineRepair'))
      }else{
        if(choice!=='approve')throw Error('unexpected repair choice')
        click('.approveEngineRepair')
        await wait(()=>one('.engineRepaired'))
        click('.verifyRepaired')
        await wait(()=>one('.runtimeChecked'))
        const report=one('dialog').innerText
        for(const item of [version,target,commit,...manifests,'No programs were run.']){
          if(!report.includes(item))throw Error('missing repaired runtime detail '+item)
        }
        if(report.includes(key))throw Error('runtime key retained after repair')
      }
      """, arguments: ["installation": CommandLine.arguments[4], "choice": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 0,
          recordPicks == (CommandLine.arguments[4].contains("\"digest\"") ? 1 : 0),
          observedOperations.filter({ $0 == "approve" }).count == (CommandLine.arguments[3] == "approve" ? 1 : 0),
          !observedOperations.contains("checkengines")
        else { exit(10) }
        print("Offline runtime repair passed", CommandLine.arguments[3])
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--remove-runtime" {
    check(openRuntimes + """

      const {key,version}=JSON.parse(installation)
      if(!one('.runtimeOnline').disabled || !one('dialog').innerText.includes(version))
        throw Error('expected installed offline runtime')
      click('.removeEngine')
      await wait(()=>one('.removeEngineKey'))
      one('.removeEngineKey').value=key
      one('.removeEngineKey').dispatchEvent(new Event('input'))
      click('.reviewEngineRemoval')
      if(choice==='protected'){
        await wait(()=>one('.releaseEngine'))
        if(one('.engineRemovalConfirm') || one('.approveEngineRemoval'))
          throw Error('protected removal allowed before separate review')
        click('.releaseEngine')
      }
      await wait(()=>one('.engineRemovalConfirm'))
      const confirm=one('.engineRemovalConfirm')
      const approve=one('.approveEngineRemoval')
      if(!one('dialog').innerText.includes(version) || !approve.disabled || confirm.value!=='')
        throw Error('runtime removal missing explicit confirmation')
      const enter=value=>{
        confirm.value=value
        confirm.dispatchEvent(new Event('input'))
        if(approve.disabled!==(value!==version))throw Error('incorrect runtime removal confirmation state')
      }
      enter(version.slice(1))
      enter(version+'0')
      enter(version)
      enter('')
      enter(version)
      if(choice==='cancel'||choice==='protected'){
        click('.cancelEngineRemoval')
        await wait(()=>one('.removeEngineKey') && !one('.approveEngineRemoval'))
        if(choice==='protected'){
          click('.reviewEngineRemoval')
          await wait(()=>one('.releaseEngine'))
          if(one('.approveEngineRemoval'))throw Error('release persisted after cancellation')
        }
      }else{
        if(choice!=='approve')throw Error('unexpected removal choice')
        click('.approveEngineRemoval')
        await wait(()=>one('.engineRemoved'))
        click('.refreshAfterRemoval')
        await wait(()=>one('.runtimeOnline'))
        if(!one('.runtimeOnline').disabled || one('dialog').innerText.includes(version) ||
           one('.removeEngine') || one('.verifyRuntime') || one('.repairEngine') || !one('.installRuntime'))
          throw Error('expected empty local runtime inventory after removal')
      }
      """, arguments: ["installation": CommandLine.arguments[4], "choice": CommandLine.arguments[3]]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 0,
          observedOperations.filter({ $0 == "approve" }).count == (CommandLine.arguments[3] == "approve" ? 1 : 0),
          !observedOperations.contains("checkengines")
        else { exit(10) }
        print("Offline runtime removal passed", CommandLine.arguments[3])
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 5,
    ["--cache-copy", "--cache-finish", "--cache-clear"].contains(CommandLine.arguments[2])
  {
    check(openRuntimes + """

      const {key,version,target,digest}=JSON.parse(installation)
      if(!one('.runtimeOnline').disabled || !one('dialog').innerText.includes(version))
        throw Error('expected offline runtime for caching')
      click('.manageEngineCache')
      await wait(()=>one('.engineCacheTarget'))
      const selection=one('.engineCacheTarget')
      selection.value=target
      selection.dispatchEvent(new Event('change'))
      if(selection.value!==target)throw Error('cache target unavailable')
      one('.engineCacheKey').value=key
      one('.engineCacheKey').dispatchEvent(new Event('input'))
      click({'--cache-copy':'.previewCacheCopy','--cache-finish':'.previewCacheFinish',
             '--cache-clear':'.previewCacheClear'}[mode])
      await wait(()=>one('.approveEngineCache'))
      const review=one('dialog').innerText
      if(!review.includes(version) || !review.includes(target))throw Error('missing cache review scope')
      const approve=one('.approveEngineCache')
      const field=one('.cacheConfirmation')
      if(mode==='--cache-copy'){
        if(field || approve.disabled)throw Error('unexpected cache copy approval')
      }else{
        const id=one('.cacheOperationId').textContent
        if(!id || field.value!=='' || !approve.disabled)throw Error('missing cache deletion confirmation')
        for(const value of [version,id.slice(1),id,'',id]){
          field.value=value
          field.dispatchEvent(new Event('input'))
          if(approve.disabled!==(value!==id))throw Error('expected exact cache operation ID')
        }
      }
      if(choice==='cancel'){
        click('.cancelEngineCache')
        await wait(()=>one('.engineCacheKey') && !one('.approveEngineCache'))
      }else{
        if(choice!=='approve')throw Error('unexpected cache decision')
        click('.approveEngineCache')
        await wait(()=>one('.engineCacheDone'))
        click('.verifyCached')
        await wait(()=>one('.runtimeChecked'))
        const report=one('dialog').innerText
        const status=mode==='--cache-clear'?'Space for a private copy':'Private cache'
        for(const item of [version,target,digest,status,'No programs were run.']){
          if(!report.includes(item))throw Error('missing cache report detail '+item)
        }
        if(report.includes(key))throw Error('key retained after cache operation')
      }
      """, arguments: [
        "mode": CommandLine.arguments[2], "choice": CommandLine.arguments[3],
        "installation": CommandLine.arguments[4],
      ]) {
        try? host.input.fileHandleForWriting.close()
        host.process.waitUntilExit()
        guard host.process.terminationStatus == 0, picks == 0,
          observedOperations.filter({ $0 == "approve" }).count == (CommandLine.arguments[3] == "approve" ? 1 : 0),
          !observedOperations.contains("checkengines")
        else { exit(10) }
        print("Offline runtime cache passed", CommandLine.arguments[2], CommandLine.arguments[3])
        exit(0)
    }
    return
  }
  if CommandLine.arguments.count == 3, CommandLine.arguments[2] == "--runtime-online" {
    let env = ProcessInfo.processInfo.environment
    guard env["RLQ_RUNTIME_SMOKE"] == "1", env["RELIQUARY_OFFLINE"] != "1" else { exit(10) }
    check(openRuntimes + """

      if(one('.runtimeOnline').disabled || one('.runtimeRelease'))throw Error('unexpected release status')
      click('.runtimeOnline')
      await wait(()=>one('.confirmRuntimeOnline'))
      click('dialog .actions button:first-child')
      await wait(()=>one('.runtimeOnline'))
      if(one('.runtimeRelease'))throw Error('cancelled release check')
      click('.runtimeOnline')
      await wait(()=>one('.confirmRuntimeOnline'))
      """) {
      guard !observedOperations.contains("checkengines") else { exit(10) }
      check("""
        click('.confirmRuntimeOnline')
        await wait(()=>one('.runtimeRelease'),1200)
        const values=Array.from(document.querySelectorAll('.runtimeRelease > .fact bdi'),cell=>cell.textContent)
        if(!/^v[0-9]+[.][0-9]+[.][0-9]+$/.test(values[0]) || !/^[0-9a-f]{40}$/.test(values[1]))
          throw Error('missing stable runtime tag or commit')
        const groups=[]
        for(const selector of ['.runtimeStandard','.runtimeExtended']){
          const group=one(selector)
          const missing=Array.from(group.querySelectorAll('.runtimeMissing bdi'),row=>row.textContent)
          if(!!group.querySelector('.runtimeComplete')!==(missing.length===0) ||
              new Set(missing).size!==missing.length ||
              missing.some(text=>!/^(macos|linux|windows)-(arm64|x64)-(metal|cpu|vulkan|cuda|cudart)$/.test(text)))
            throw Error('unexpected release target coverage '+selector)
          groups.push(missing)
        }
        if(!groups[0].every(id=>groups[1].includes(id)))throw Error('inconsistent missing targets')
        const missing=new Set(groups[1])
        const unavailable=['macos-arm64-metal',...['linux','windows'].flatMap(os=>
          ['x64','arm64'].map(arch=>os+'-'+arch))].every(id=>id==='macos-arm64-metal'?
          missing.has(id):missing.has(id+'-cpu') && missing.has(id+'-vulkan') &&
            (missing.has(id+'-cuda') || missing.has(id+'-cudart')))
        if(one('.fetchRuntime').disabled!==unavailable || !!one('.runtimeUnavailable')!==unavailable ||
          one('.installRuntime').disabled)throw Error('runtime availability')
        if(!unavailable){
          click('.fetchRuntime')
          await wait(()=>one('.installVersion'))
          if(!one('.installVersion').readOnly || one('.installVersion').value!==values[0] ||
            [...one('.installSelection').options].some(o=>missing.has(o.value)))
            throw Error('missing runtime offered')
        }
        window.smokeRuntimeChooser()
        const platform=one('.installSelection')
        if(!one('.installVersion').readOnly||one('.installVersion').value!=='v1.2.3'||
          platform.value!==''||Array.from(platform.options,o=>o.value).join(',')!==',macos-arm64-metal')
          throw Error('partial listing selected a fallback or offered incomplete CUDA')
        click('.chooseFetch')
        await wait(()=>platform.getAttribute('aria-invalid')==='true')
        if(!one('.installError').textContent)throw Error('missing platform choice guidance')
        """) {
          try? host.input.fileHandleForWriting.close()
          host.process.waitUntilExit()
          guard host.process.terminationStatus == 0,
            observedOperations.filter({ $0 == "checkengines" }).count == 1
          else { exit(10) }
          print("Explicit runtime release metadata check passed")
          exit(0)
      }
    }
    return
  }
  let inspectHistory = """
    const inspectHistory=async(count,operation)=>{
      click('.driveHistory')
      await wait(()=>one('dialog[open] .historyNotice') && one('.historyModel'))
      const models=()=>Array.from(document.querySelectorAll('dialog .historyModel'),row=>row.innerText)
      const rows=models()
      if(rows.length!==count || !['cedar','dune','luna','estuary'].every(name=>rows.some(row=>row.includes(name))))
        throw Error('incomplete remembered inventory')
      if(!one('.historyNotice').innerText.trim() || one('dialog').textContent.includes('private sentinel'))
        throw Error('missing history notice or private chat exposed')
      click('.historyActivity')
      await wait(()=>one('dialog .historyEntry'))
      const entries=Array.from(document.querySelectorAll('dialog .historyEntry'),row=>row.innerText)
      if(entries.length<5 || (operation && !entries.some(row=>row.includes(operation))))
        throw Error('missing recorded operation')
      if(one('dialog').textContent.includes('private sentinel'))throw Error('private chat exposed in activity')
      click('.historyModels')
      await wait(()=>one('dialog .historyModel'))
      if(JSON.stringify(models())!==JSON.stringify(rows))throw Error('remembered inventory changed on return')
      click('dialog .actions button')
      await wait(()=>!one('dialog[open]'))
    }
    """
  if CommandLine.arguments.count == 4, CommandLine.arguments[2] == "--disconnected" {
    guard let operation = UUID(uuidString: CommandLine.arguments[3]) else { exit(9) }
    check(inspectHistory + """

      click('[data-page=drives]')
      await wait(()=>one('.driveRow .manageDrive'))
      if(!one('.driveRow').innerText.includes('Travel') || one('.driveRow .link') || one('.tile'))
        throw Error('expected disconnected drive')
      click('.manageDrive')
      if(one('.trashVault') || one('.drill'))throw Error('connected controls on disconnected drive')
      await inspectHistory(4,'\(operation.uuidString.lowercased())')
      """
    ) {
      try? host.input.fileHandleForWriting.close()
      host.process.waitUntilExit()
      guard host.process.terminationStatus == 0 else { exit(4) }
      print("Disconnected drive history checks passed")
      exit(0)
    }
    return
  }
  let requireJob = ProcessInfo.processInfo.environment["RLQ_JOB_SMOKE"] != nil
  let profile = """
    click('[data-page=drives]')
    click('.agentJobs')
    await wait(()=>one('.pendingApprovals'))
    click('.pendingApprovals')
    await wait(()=>one('.approvalsPage'))
    const verifyApprovals=()=>{
      const text=one('dialog').innerText
      if(!text.includes('separate trusted terminal') || one('dialog input, dialog .primary, dialog .confirmAction') ||
          ['job-source','private sentinel','mcp.save.','/Travel'].some(secret=>text.includes(secret)))
        throw Error('approval discovery exposed details or allowed a decision')
      if(pendingID){
        if(document.querySelectorAll('.approvalItem').length!==1 ||
          one('.approvalCommand')?.textContent!=='rlq approve '+pendingID ||
          !text.includes('Import folder') || !text.includes('No network access requested'))
          throw Error('wrong pending approval')
      }else if(!one('.approvalsEmpty') || one('.approvalCommand'))throw Error('unexpected approval')
    }
    verifyApprovals()
    const pageBeforeRefresh=one('.approvalsPage')
    click('.approvalsRefresh')
    await wait(()=>one('.approvalsPage') && one('.approvalsPage')!==pageBeforeRefresh)
    verifyApprovals()
    if(pendingID){
      click('.declineRequest')
      await wait(()=>one('.declineReview'))
      if(!one('.confirmDecline').disabled)throw Error('unexpected prefilled refusal')
      click('.cancelDecline')
      await wait(()=>one('.approvalsPage'))
      verifyApprovals()
      click('.declineRequest')
      await wait(()=>one('.declineID'))
      const typeID=value=>{
        const input=one('.declineID')
        input.value=value
        input.dispatchEvent(new Event('input',{bubbles:true}))
      }
      typeID(' '+pendingID)
      if(!one('.confirmDecline').disabled)throw Error('inexact refusal enabled')
      typeID(pendingID)
      if(one('.confirmDecline').disabled)throw Error('refusal unavailable')
      click('.confirmDecline')
      await wait(()=>one('.declinedRequest'))
      click('.declineList')
      await wait(()=>one('.approvalsEmpty'))
      if(one('.approvalItem'))throw Error('declined request still pending')
    }
    click('.approvalsBack')
    await wait(()=>one('.jobsPage'))
    click('dialog .actions button')
    await wait(()=>!one('dialog[open]'))
    const openSettings=async()=>{
      await wait(()=>one('.profileSettings'))
      click('.profileSettings')
      await wait(()=>one('dialog[open] .historyToggle') && one('.gatewayPort') && one('.gatewayIdle'))
      if(one('dialog').textContent.includes('private sentinel'))throw Error('saved chat in settings')
    }
    const cancelSetting=async()=>{
      click('dialog .actions button:first-child')
      await wait(()=>!one('dialog[open]'))
    }
    const approveSetting=async selector=>{
      click(selector)
      await wait(()=>one('.settingConfirm'))
      if(one('.historyConsent') || one('.settingConfirm').disabled)throw Error('unexpected consent')
      click('.settingConfirm')
      await done()
      await openSettings()
    }
    await openSettings()
    click('.historyToggle')
    await wait(()=>one('.historyConsent'))
    click('.historyConsent')
    await window.webkit.messageHandlers.library.postMessage({op:'cancel'})
    click('.settingConfirm')
    await wait(()=>one('.refreshSettings'))
    click('.refreshSettings')
    await wait(()=>one('.historyToggle'))
    if(one('.historyDefault'))throw Error('stale approval changed settings')
    await cancelSetting()
    for(const cancel of [true,false]){
      await openSettings()
      if(one('.historyDefault') || one('.portDefault') || one('.gatewayPort').value!=='8642')
        throw Error('unexpected custom profile')
      click('.historyToggle')
      await wait(()=>one('.historyConsent'))
      if(one('.historyConsent').checked || !one('.settingConfirm').disabled)throw Error('implicit chat consent')
      click('.historyConsent')
      if(one('.settingConfirm').disabled)throw Error('consent ignored')
      if(cancel){
        click('.historyConsent')
        if(!one('.settingConfirm').disabled)throw Error('withdrawn consent')
        await cancelSetting()
      }else{
        click('.settingConfirm')
        await done()
      }
    }
    await openSettings()
    if(!one('.historyDefault'))throw Error('missing history override')
    const turnOff=one('.historyToggle').textContent
    await approveSetting('.historyToggle')
    if(!one('.historyDefault') || one('.historyToggle').textContent===turnOff)throw Error('history still enabled')
    await cancelSetting()
    for(const cancel of [true,false]){
      click('.undoChange')
      await wait(()=>one('dialog[open] .undoReview') && one('.undoConfirm'))
      if(!one('.historyConsent') || one('.historyConsent').checked || !one('.undoConfirm').disabled)
        throw Error('undo would enable history without fresh consent')
      if(one('dialog').textContent.includes('private sentinel'))throw Error('chat disclosed in undo')
      click('.historyConsent')
      if(one('.undoConfirm').disabled)throw Error('undo consent ignored')
      if(cancel){
        await cancelSetting()
        await openSettings()
        if(one('.historyToggle').textContent===turnOff)throw Error('cancelled undo enabled history')
        await cancelSetting()
      }else{
        click('.undoConfirm')
        await done()
      }
    }
    click('.undoChange')
    await wait(()=>one('dialog[open] .undoEmpty'))
    if(one('.undoConfirm'))throw Error('consumed undo can be repeated')
    await cancelSetting()
    await openSettings()
    if(one('.historyToggle').textContent!==turnOff)throw Error('history undo not applied')
    await approveSetting('.historyDefault')
    if(one('.historyDefault'))throw Error('history default not restored')
    const editPort=value=>{
      one('.gatewayPort').value=value
      one('.gatewayPort').dispatchEvent(new Event('input'))
    }
    for(const invalid of ['0','65536']){
      editPort(invalid)
      click('.portReview')
      if(!one('dialog .error[role=alert]')?.textContent || one('.settingConfirm'))throw Error('invalid port '+invalid)
    }
    editPort('49321')
    click('.portReview')
    await wait(()=>one('.settingConfirm'))
    if(!one('dialog').innerText.includes('49321'))throw Error('port missing from review')
    await cancelSetting()
    await openSettings()
    if(one('.portDefault') || one('.gatewayPort').value!=='8642')throw Error('cancelled port saved')
    editPort('49321')
    await approveSetting('.portReview')
    if(!one('.portDefault') || one('.gatewayPort').value!=='49321')throw Error('port not saved')
    await approveSetting('.portDefault')
    if(one('.portDefault') || one('.gatewayPort').value!=='8642')throw Error('port default not restored')
    const editIdle=value=>{
      one('.gatewayIdle').value=value
      one('.gatewayIdle').dispatchEvent(new Event('input'))
    }
    const defaultIdle=()=>{
      if(one('.idleDefault') || one('.gatewayIdle').value!=='10')throw Error('unexpected idle override')
    }
    defaultIdle()
    for(const invalid of ['0','1441','01']){
      editIdle(invalid)
      click('.idleReview')
      if(!one('.idleError[role=alert]')?.textContent || !one('.gatewayIdle[aria-invalid=true]') ||
         one('.settingConfirm'))throw Error('invalid idle timeout '+invalid)
    }
    editIdle('30')
    click('.idleReview')
    await wait(()=>one('.settingConfirm'))
    if(!one('dialog').innerText.includes('10 min (default)') || !one('dialog').innerText.includes('30 min'))
      throw Error('missing timeout change')
    await cancelSetting()
    await openSettings()
    defaultIdle()
    editIdle('30')
    await approveSetting('.idleReview')
    if(!one('.idleDefault') || one('.gatewayIdle').value!=='30' || one('.gatewayPort').value!=='8642')
      throw Error('idle timeout not saved independently')
    await approveSetting('.idleDefault')
    defaultIdle()
    await cancelSetting()
    click('.undoChange')
    await wait(()=>one('dialog[open] .undoReview') && one('.undoConfirm'))
    if(!one('dialog').innerText.includes('Restore the previous idle timeout') ||
       !one('dialog').innerText.includes('30 min') || one('.historyConsent') || one('.undoConfirm').disabled)
      throw Error('invalid idle undo')
    click('.undoConfirm')
    await done()
    await openSettings()
    if(!one('.idleDefault') || one('.gatewayIdle').value!=='30')throw Error('idle undo not applied')
    await approveSetting('.idleDefault')
    defaultIdle()
    await cancelSetting()
    """
  let inspectAll = """
    const driveID=one('.driveRow').textContent.match(/[a-f0-9-]{36}/)?.[0]
    click('[data-page=checks]')
    await wait(()=>one('.inspectAll'))
    const copies=Array.from(document.querySelectorAll('.checks .tile'),tile=>({
      name:tile.querySelector('.model').textContent,id:tile.dataset.id
    }))
    const damaged=copies.find(copy=>copy.name==='luna')
    if(!damaged||copies.length!==4)throw Error('expected four live copies')
    const filter=one('input[type=search]')
    filter.value='cedar'
    filter.dispatchEvent(new Event('input'))
    if(document.querySelectorAll('.checks .tile').length!==1||one('.model').textContent!=='cedar')
      throw Error('failed to hide damaged model')
    const review=async()=>{
      click('.inspectAll')
      await wait(()=>one('.inspectAllReview'))
      const text=one('.inspectAllReview').textContent
      const facts=Array.from(document.querySelectorAll('.inspectAllReview .fact bdi'),b=>b.textContent)
      if(document.activeElement!==one('.cancelInspectAll')||!text.includes('Travel')||
        !driveID||!text.includes(driveID)||!facts.includes('4')||!text.includes('20.5')||one('.inspectAllReport'))
        throw Error('whole drive review missing or not cancel-first')
    }
    await review()
    click('.cancelInspectAll')
    await wait(()=>!one('dialog[open]'))
    await review()
    click('.startInspectAll')
    await wait(()=>one('.inspectAllReport'))
    const results=Array.from(document.querySelectorAll('.inspectAllRow'))
    if(results.length!==copies.length||!results[0].classList.contains('damaged')||
      one('.runCheck')||one('.providerCheck')||one('.recoverModel'))
      throw Error('unexpected results or action for a mixed drive')
    for(const copy of copies){
      const row=results.find(r=>r.textContent.includes(copy.id))
      if(!row?.textContent.includes(copy.name)||!row.querySelector('.openChecked')||
        !row.classList.contains(copy===damaged?'damaged':'verified'))
        throw Error('missing or misclassified model '+copy.name)
    }
    click('.inspectAllRow.damaged .openChecked')
    await wait(()=>one('.inspectSaved'))
    if(!one('dialog .identity').textContent.includes(damaged.id))throw Error('wrong model opened')
    click('.inspectSaved')
    await wait(()=>one('.recoverModel'))
    const details=one('dialog').textContent
    if(!details.includes(damaged.id)||!details.includes('Truncated file')||
      !details.includes('files/weights.bin')||one('.runCheck')||one('.providerCheck'))
      throw Error('damaged copy detail mismatch')
    click('dialog .actions button:first-child')
    await wait(()=>!one('dialog[open]'))
    if(!filter.isConnected||filter.value!=='cedar'||document.querySelectorAll('.checks .tile').length!==1)
      throw Error('whole drive inspection changed the current filter')
    filter.value=''
    filter.dispatchEvent(new Event('input'))
    """
  let flows = inspectHistory + """

    let blocked=false
    try {
      await window.webkit.messageHandlers.library.postMessage({
        op:'compare',models:'[]',repeat:'2',blind:'true',file:'private-example.yaml'
      })
    } catch { blocked=true }
    if(!blocked)throw Error('comparison accepted a browser path')
    let rejectedPath=false
    try {
      await window.webkit.messageHandlers.library.postMessage({
        op:'helperevidence',drive:'unused',observer:observerKey,digest:historyDigest,folder:'private'
      })
    } catch { rejectedPath=true }
    if(!rejectedPath)throw Error('helper review accepted a browser path')
    click('.compareModels')
    await wait(()=>one('dialog .compareChoice'))
    const choices=Array.from(document.querySelectorAll('dialog .compareChoice'))
    if(choices.length!==4)throw Error('comparison choices')
    for(const box of choices){
      const select=/cedar|dune/i.test(box.closest('label').textContent)
      if(box.checked!==select)box.click()
    }
    if(document.querySelectorAll('dialog .compareChoice:checked').length!==2)throw Error('comparison selection')
    const localJudge=one('.compareJudge')
    if(localJudge){
      if(localJudge.value||localJudge.disabled||localJudge.options.length!==3)throw Error('judge default')
      const otherJudge=Array.from(localJudge.options).find(o=>/estuary/i.test(o.textContent))
      if(!otherJudge)throw Error('judge choices')
      localJudge.value=otherJudge.value
      localJudge.dispatchEvent(new Event('change'))
      click('.comparePreview')
      if(!one('.runtimeOptions').open||!one('dialog .error').textContent)throw Error('judge runtime requirement')
      const addJudge=choices.find(b=>/estuary/i.test(b.closest('label').textContent))
      addJudge.click()
      if(localJudge.value||localJudge.options.length!==2)throw Error('judge included in comparison')
      addJudge.click()
    }
    one('.compareRepeat').value='2'
    one('.compareRepeat').dispatchEvent(new Event('input'))
    click('.compareBlind')
    one('.runtimeKey').value='incomplete'
    click('.comparePreview')
    if(!one('.runtimeOptions').open||!one('dialog .error').textContent)throw Error('comparison requires version')
    one('.runtimeKey').value=''
    const firstPreview=one('#sheetTitle')
    click('.comparePreview')
    await wait(()=>!firstPreview.isConnected && one('.comparePreview'))
    if(!one('.compareBlind').checked||one('.compareRepeat').value!=='2'||
      document.querySelectorAll('dialog .compareChoice:checked').length!==2)throw Error('comparison cancelled')
    click('.comparePreview')
    await wait(()=>one('.compareResult'))
    if(one('.compareRun'))throw Error('comparison preview offered unqualified execution')
    const stats=one('.compareResult').textContent
    if(!stats.includes('3200')||!stats.includes('4'))throw Error('comparison counts')
    if(/comparison-private-sentinel|private-example|cedar|dune/i.test(one('dialog').textContent))
      throw Error('comparison disclosure')
    click('dialog .actions button:first-child')
    await wait(()=>!one('dialog[open]'))
    for(const width of [1440,1024,768,360]) {
        await window.webkit.messageHandlers.resize.postMessage(width)
        await wait(()=>innerWidth===width)
        if(document.documentElement.scrollWidth>width)throw Error('overflow '+width)
    }
    await window.webkit.messageHandlers.resize.postMessage(1440)
    await wait(()=>innerWidth===1440)
    click('.unfinished')
    click('.checkCleanup')
    await wait(()=>one('dialog .error'))
    if(one('dialog .confirmAction'))throw Error('unsigned cleanup offered')
    click('dialog .actions button')
    const search=one('input[type=search]')
    search.value='luna'
    search.dispatchEvent(new Event('input'))
    if(document.querySelectorAll('.tile').length!==1)throw Error('filter')
    click('.more')
    const key=k=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:k,bubbles:true}))
    const first=one('.menu button'), last=one('.menu button:last-child')
    key('End')
    if(document.activeElement!==last)throw Error('end of menu')
    key('Home')
    if(document.activeElement!==first)throw Error('start of menu')
    key('ArrowUp')
    if(document.activeElement!==last)throw Error('wrap menu')
    key('Escape')
    if(one('.menu') || document.activeElement!==one('.more'))throw Error('focus')
    click('.star')
    await wait(()=>one('.star[aria-pressed=true]'))
    click('.favorites')
    click('.cover')
    click('.addCollection')
    click('dialog .primary')
    one('.rename').value='Test shelf'
    click('dialog .primary')
    await wait(()=>one('.membership[aria-pressed=true]'))
    click('dialog .actions button')
    click('.collections')
    click('.openCollection')
    if(!one('.chip')||!one('.star[aria-pressed=true]'))throw Error('collection membership')
    click('.applied .link')
    click('.cover')
    click('dialog .primary')
    await wait(()=>one('dialog details'))
    const report=one('dialog')
    if(!report.innerText.includes('Truncated file')||!report.innerText.includes('files/weights.bin'))throw Error('file damage')
    if(one('.runCheck')||one('.providerCheck'))throw Error('runtime controls on damaged inspection')
    const previous=one('dialog .primary')
    previous.click()
    await wait(()=>!previous.isConnected && one('dialog .primary') && one('dialog details'))
    click('dialog .primary')
    await wait(()=>one('dialog .success') && !one('dialog .primary'))
    const oldTile=one('.tile')
    click('dialog .actions button')
    await wait(()=>!oldTile.isConnected && one('.tile') && !one('dialog[open]'))
    click('.cover')
    click('dialog .primary')
    await wait(()=>one('dialog .success') && one('dialog details'))
    click('dialog .actions button')
    click('[data-page=drives]')
    await wait(()=>one('.driveRow'))
    click('nav button:first-child')
    click('.title .primary')
    await wait(()=>one('.sourceGrid'))
    if(document.querySelectorAll('.sourceCard').length!==8)throw Error('catalog')
    const term=one('.sourceFind input')
    term.value='deepseek'
    term.dispatchEvent(new Event('input'))
    if(document.querySelectorAll('.sourceCard').length!==1)throw Error('catalog filter')
    term.value=''
    term.dispatchEvent(new Event('input'))
    for(const width of [1440,1024,768,360]) {
      await window.webkit.messageHandlers.resize.postMessage(width)
      await wait(()=>innerWidth===width)
      if(document.documentElement.scrollWidth>width)throw Error('browse overflow '+width)
    }
    await window.webkit.messageHandlers.resize.postMessage(1440)
    await wait(()=>innerWidth===1440)
    click('.webSource')
    if(expectedOffline){
      if(!one('dialog .primary').disabled)throw Error('link review enabled offline')
    }else{
      one('dialog input').value='http://localhost/a'
      click('dialog .primary')
      if(!one('dialog .error').textContent)throw Error('link validation')
    }
    click('dialog .actions button')
    click('.folderSource')
    await wait(()=>one('dialog[open] details') && one('dialog .primary'))
    if(!one('dialog').innerText.includes('silver-pine'))throw Error('review')
    click('dialog .actions button:first-child')
    await wait(()=>!one('dialog[open]'))
    await new Promise(r=>setTimeout(r,150))
    click('.folderSource')
    await wait(()=>one('dialog[open] details') && one('dialog .primary'))
    click('dialog .primary')
    await wait(()=>one('dialog[open] details') && one('.openSaved'))
    click('dialog .actions button')
    await wait(()=>document.querySelectorAll('.tile').length===5 && !one('dialog[open]'))
    click('[data-page=drives]')
    click('main .actions .primary')
    await wait(()=>one('dialog .rename'))
    click('dialog .primary')
    if(!one('dialog .error').textContent)throw Error('name validation')
    one('dialog .rename').value='Archive'
    click('dialog .primary')
    await wait(()=>one('dialog details') && one('dialog .primary'))
    click('dialog .primary')
    await wait(()=>one('dialog[open] details') && !one('dialog .primary'))
    click('dialog .receiptKits')
    await wait(()=>one('.addKit'))
    if(!one('dialog').innerText.includes('Archive'))throw Error('creation kit target')
    click('dialog .actions button')
    await wait(()=>one('.empty') && !one('dialog[open]'))
    click('[data-page=drives]')
    Array.from(document.querySelectorAll('.driveRow')).find(d=>d.innerText.includes('Travel')).querySelector('button').click()
    await wait(()=>one('.notice') && !one('dialog[open]'))
    click('.notice button:last-child')
    if(!one('dialog .primary').disabled)throw Error('preselected drive')
    click('dialog input[type=radio]')
    click('dialog .primary')
    await wait(()=>one('dialog details') && one('dialog .primary'))
    if(!one('dialog').innerText.includes('Shared storage'))throw Error('shared storage warning')
    click('dialog .primary')
    await wait(()=>one('dialog[open] details') && one('dialog .primary'))
    if(!one('dialog .receiptKits'))throw Error('missing backup kit controls')
    click('dialog .primary')
    click('dialog .primary')
    await wait(()=>one('dialog[open] details') && !one('dialog .primary'))
    if(!one('dialog').innerText.includes('Shared storage'))throw Error('independence')
    const previousNotice=one('.notice')
    click('dialog .actions button')
    await wait(()=>one('.notice') && !previousNotice.isConnected && !one('dialog[open]'))
    click('.theme');click('.menu button:nth-child(2)')
    for(const width of [1440,1024,768,360]) {
        await window.webkit.messageHandlers.resize.postMessage(width)
        await wait(()=>innerWidth===width)
        if(document.documentElement.scrollWidth>width)throw Error('overflow '+width)
    }
    await window.webkit.messageHandlers.resize.postMessage(1024)
    await wait(()=>innerWidth===1024)
    const review=async()=>{
      await wait(()=>one('.confirmAction'))
      click('.confirmAction')
      await done()
    }
    click('[data-page=sources]')
    click('.spacePlan')
    click('dialog .primary')
    await wait(()=>one('.spaceChoice .link'))
    click('.spaceChoice .link')
    await wait(()=>one('.confirmAction'))
    click('dialog .actions button')
    await wait(()=>!one('dialog[open]'))
    click('.spacePlan')
    one('.spaceSize').value='0'
    click('dialog .primary')
    if(!one('.spaceSize').validationMessage)throw Error('invalid size accepted')
    one('.spaceSize').value='250'
    click('.spaceUses input[value=vision]')
    click('dialog .primary')
    await wait(()=>one('.spaceResult'))
    if(!one('.spaceChoice')||!one('.spaceResult').innerText.includes('Vision'))throw Error('missing forecast')
    click('.editSpace')
    if(!one('.spaceUses input[value=vision]').checked)throw Error('lost preferences')
    one('.spaceSize').value='1'
    one('.spacePriority').value='models'
    click('dialog .primary')
    await wait(()=>one('.spaceGap'))
    if(one('.spaceChoice')||!one('.spaceGap').innerText.includes('Coding'))throw Error('budget exceeded')
    click('dialog .actions button')
    click('.wishes')
    click('dialog .primary')
    one('dialog .rename').value='example/one'
    click('dialog .primary')
    await review()
    const alertState=async(state,enable,disable)=>{
      await wait(()=>one('.sourceAlertState')?.textContent.trim()===state)
      if(!!one('.enableAlerts')!==enable||!!one('.disableAlerts')!==disable)
        throw Error('incorrect daily alert choices')
    }
    const daily=async(enable,targets,approve)=>{
      click(enable?'.enableAlerts':'.disableAlerts')
      await wait(()=>one('.approveAlerts'))
      const rows=Array.from(document.querySelectorAll('.alertTarget'))
      if(rows.length!==targets.length||targets.some(repo=>!rows.some(row=>row.textContent.includes(repo))))
        throw Error('daily alert scope')
      if(!approve){click('.cancelAlerts');return}
      click('.approveAlerts')
      await wait(()=>one('.alertsSaved'))
      click('.backToSources')
    }
    click('.sourceChanges')
    await alertState('Off',true,false)
    await daily(true,['example/one'],false)
    await alertState('Off',true,false)
    await daily(true,['example/one'],true)
    await alertState('On',false,true)
    click('dialog .actions button')
    await wait(()=>!one('dialog[open]'))
    click('.wishes')
    click('dialog .primary')
    one('dialog .rename').value='example/two'
    click('dialog .primary')
    await review()
    click('.sourceChanges')
    await alertState('Sources changed',true,true)
    await daily(true,['example/one','example/two'],false)
    await alertState('Sources changed',true,true)
    await daily(false,[],false)
    await alertState('Sources changed',true,true)
    await daily(false,[],true)
    await alertState('Off',true,false)
    click('dialog .actions button')
    await wait(()=>!one('dialog[open]'))
    click('.wishes')
    if(!one('dialog').innerText.includes('example/one'))throw Error('missing wish')
    click('dialog .danger')
    await review()
    click('.wishes')
    click('dialog .danger')
    await review()
    click('[data-page=models]')
    const cedar=()=>Array.from(document.querySelectorAll('.model')).find(b=>b.innerText.includes('cedar'))
    cedar().click()
    click('.exportRecords')
    click('dialog .primary')
    await wait(()=>one('dialog details') && one('dialog .primary'))
    if(!one('dialog').innerText.includes('Shared storage') || !one('dialog').innerText.includes('recovery-'))throw Error('export review')
    click('dialog .primary')
    await wait(()=>one('.recordReminder'))
    const digest=Array.from(document.querySelectorAll('dialog bdi')).map(n=>n.textContent).find(s=>/^[a-f0-9]{64}$/.test(s))
    if(!digest)throw Error('missing digest')
    await done()
    click('[data-page=drives]')
    click('.verifyRecords')
    one('.recordReference').value='bad'
    click('dialog .primary')
    if(!one('dialog .error').textContent)throw Error('digest validation')
    one('.recordReference').value=digest
    click('dialog .primary')
    await wait(()=>one('dialog .success'))
    if(!one('dialog .success').innerText.includes('matches your reference'))throw Error('export mismatch')
    click('dialog .actions button')
    click('[data-page=models]')
    cedar().click()
    click('.renameModel')
    one('.rename').value='New display name'
    click('dialog .primary')
    await wait(()=>!one('dialog[open]')&&one('main').innerText.includes('New display name'))
    const renamed=()=>Array.from(document.querySelectorAll('.model')).find(b=>b.innerText.includes('New display name'))
    const renamedID=renamed().closest('[data-id]').dataset.id
    renamed().click()
    click('.trashModel')
    await review()
    if(renamed())throw Error('trashed model still shown')
    click('[data-page=drives]')
    click('.undoChange')
    await wait(()=>one('dialog[open] .undoReview') && one('.undoConfirm'))
    if(!one('dialog').innerText.includes(renamedID) || one('.historyConsent') || one('.undoConfirm').disabled)
      throw Error('incorrect model undo review')
    click('.undoConfirm')
    await done()
    click('[data-page=models]')
    if(renamed()?.closest('[data-id]').dataset.id!==renamedID)throw Error('model undo lost identity or name')
    renamed().click()
    click('.trashModel')
    await review()
    click('.openTrash')
    click('.restoreModel')
    await review()
    if(!one('main').innerText.includes('New display name'))throw Error('name lost')
    click('[data-page=drives]')
    click('.agentJobs')
    await wait(()=>one('.jobsPage'))
    if(\(requireJob) && !one('.jobDetails'))throw Error('missing cancelled job')
    if(one('.jobDetails')){
      click('.jobDetails')
      await wait(()=>one('.jobInfo'))
      if(!one('.jobInfo').innerText.includes('Cancelled')||one('.stopJob'))throw Error('job status')
      click('.jobRefresh')
      await wait(()=>one('.jobInfo'))
    }
    click('dialog .actions button')
    await wait(()=>!one('dialog[open]'))
    click('.localData')
    click('dialog .danger')
    await wait(()=>one('dialog .confirmation') || window.smokeIssue)
    if(window.smokeIssue)throw Error(window.smokeIssue)
    if(!one('dialog .confirmAction').disabled || one('dialog').textContent.includes('private sentinel'))throw Error('chat disclosure')
    const chatID=Array.from(document.querySelectorAll('dialog bdi')).find(n=>/^[a-f0-9-]{36}$/.test(n.textContent)).textContent
    one('.confirmation').value=chatID
    one('.confirmation').dispatchEvent(new Event('input'))
    await review()
    const archive=()=>Array.from(document.querySelectorAll('.driveRow')).find(d=>d.innerText.includes('Archive'))
    const manage=()=>archive().querySelector('.manageDrive').click()
    const visibleButton=selector=>{
      const b=one(selector), style=getComputedStyle(b)
      if(style.borderTopStyle==='none'||parseFloat(style.borderTopWidth)<1||b.offsetHeight<44||b.scrollWidth>b.clientWidth+1)
        throw Error('missing button affordance '+selector)
    }
    visibleButton('.manageDrive')
    const travel=()=>Array.from(document.querySelectorAll('.driveRow')).find(d=>d.innerText.includes('Travel'))
    travel().querySelector('.manageDrive').click()
    visibleButton('.driveHistory')
    await inspectHistory(5)
    travel().querySelector('.manageDrive').click()
    visibleButton('.helpers')
    click('.helpers')
    await wait(()=>one('.helperInventory'))
    if(document.querySelectorAll('.helperCandidate').length!==2)throw Error('helper inventory')
    click('.helperEvidence')
    const setHelper=(selector,value)=>{
      one(selector).value=value
      one(selector).dispatchEvent(new Event('input'))
    }
    setHelper('.helperObserver',observerKey)
    setHelper('.helperDigest',historyDigest)
    setHelper('.helperKey',observerKey)
    setHelper('.helperVersion','v1.2.3')
    click('.chooseHelperEvidence')
    await wait(()=>one('.helperKey')?.getAttribute('aria-invalid')==='true')
    if(!one('.helperError').textContent.includes('different'))throw Error('missing signer warning')
    setHelper('.helperKey','')
    setHelper('.helperVersion','')
    const firstForm=one('.helperObserver').parentElement
    click('.chooseHelperEvidence')
    await wait(()=>!firstForm.isConnected&&one('.chooseHelperEvidence'))
    if(one('.helperObserver').value!==observerKey||one('.helperDigest').value!==historyDigest)
      throw Error('evaluation picker cancellation lost pins')
    click('.chooseHelperEvidence')
    await wait(()=>one('.helperEvaluation'))
    if(!one('.helperRank').textContent.includes('Qwen')||
       document.querySelectorAll('.helperScore').length!==2||
       !one('.helperRuntime').textContent.includes('Not checked')||
       one('dialog').innerText.includes('private-helper-evaluation'))throw Error('signed helper review')
    click('dialog .actions button')
    travel().querySelector('.manageDrive').click()
    visibleButton('.drill')
    click('.drill')
    click('.runtimeOptions summary')
    one('.runtimeVersion').value='v1.0.0'
    click('dialog .primary')
    if(!one('dialog .error').innerText)throw Error('version without key')
    one('.runtimeVersion').value=''
    click('dialog .primary')
    await wait(()=>document.querySelectorAll('.drillRow').length===5)
    if(!one('dialog').innerText.includes('Runtime verification skipped'))throw Error('drill trust')
    click('dialog .actions button')
    travel().querySelector('.manageDrive').click()
    visibleButton('.fitAll')
    click('.fitAll')
    one('.tokens').value='0'
    click('dialog .primary')
    if(!one('dialog .error').textContent)throw Error('context validation')
    one('.tokens').value=''
    click('dialog .primary')
    await wait(()=>document.querySelectorAll('.fitRow').length===5)
    click('dialog .actions button')
    const memorySettings=()=>{
      travel().querySelector('.manageDrive').click()
      visibleButton('.fitSettings')
      click('.fitSettings')
    }
    memorySettings()
    if(one('.clearFit'))throw Error('unexpected memory baseline')
    click('.rememberFit')
    await wait(()=>one('.fitConfirm'))
    click('dialog .actions button:first-child')
    await wait(()=>!one('dialog[open]'))
    memorySettings()
    if(one('.clearFit'))throw Error('cancelled memory baseline')
    click('.rememberFit')
    await wait(()=>one('.fitConfirm'))
    click('.fitConfirm')
    await wait(()=>one('.fitReceipt'))
    if(!one('.fitReceipt').innerText.includes('No newly fitting models'))throw Error('memory receipt')
    await done()
    memorySettings()
    visibleButton('.clearFit')
    if(!one('.rememberFit').textContent.includes('Update memory fit'))throw Error('missing fit update')
    click('.rememberFit')
    await wait(()=>one('.fitConfirm'))
    click('.fitConfirm')
    await done()
    memorySettings()
    click('.clearFit')
    await wait(()=>one('.fitConfirm'))
    click('.fitConfirm')
    await done()
    memorySettings()
    if(one('.clearFit'))throw Error('memory baseline not cleared')
    click('dialog .actions button')
    travel().querySelector('.manageDrive').click()
    visibleButton('.backupAll')
    visibleButton('.verifyAll')
    click('.backupAll')
    if(!one('dialog .primary').disabled)throw Error('implicit batch target')
    click('dialog input[type=radio]')
    click('dialog .primary')
    await wait(()=>document.querySelectorAll('dialog .backupRow').length===5)
    if(!one('dialog').innerText.includes('Shared storage'))throw Error('batch storage warning')
    click('dialog .primary')
    await wait(()=>one('dialog .success') && one('dialog .primary'))
    click('dialog .primary')
    click('dialog .primary')
    await wait(()=>document.querySelectorAll('dialog .backupRow').length===5 && one('dialog .success'))
    if(!one('dialog .success').innerText.includes('5 of 5'))throw Error('batch verification')
    await done()
    const vaultId=archive().innerText.match(/[a-f0-9-]{36}/)[0]
    // Create a second destination with no copies. All three folders live on
    // the same disposable volume, so two verified vaults count as one disk.
    const sourceId=travel().innerText.match(/[a-f0-9-]{36}/)[0]
    click('main .actions .primary')
    await wait(()=>one('dialog .rename'))
    one('dialog .rename').value='Spare'
    click('dialog .primary')
    await wait(()=>one('dialog details')&&one('dialog .primary'))
    click('dialog .primary')
    await done()
    await wait(()=>one('.empty')&&!one('dialog[open]'))
    click('[data-page=drives]')
    const spare=Array.from(document.querySelectorAll('.driveRow')).find(d=>d.innerText.includes('Spare'))
    const spareId=spare.innerText.match(/[a-f0-9-]{36}/)[0]
    travel().querySelector('button').click()
    await wait(()=>renamed()&&!one('dialog[open]'))
    renamed().click()
    const settings=Array.from(document.querySelectorAll('dialog button')).find(b=>b.textContent.trim()==='Backup settings')
    if(!settings)throw Error('missing copy goal settings')
    settings.click()
    one('dialog input[type=number]').value='3'
    click('dialog .primary')
    await review()
    click('[data-page=drives]')
    travel().querySelector('.manageDrive').click()
    click('.verifyAll')
    const targets=Array.from(document.querySelectorAll('dialog input[type=checkbox][name=target]'))
    if(targets.length!==2||targets.some(box=>box.checked)||!one('dialog .primary').disabled)
      throw Error('multi-target selection must be explicit')
    for(const id of [vaultId,spareId]){
      const box=targets.find(box=>box.value===id)
      if(!box)throw Error('missing registered verification target')
      box.click()
    }
    if(targets.some(box=>!box.checked)||one('dialog .primary').disabled)throw Error('multi-target selection')
    click('dialog .primary')
    if(![vaultId,spareId].every(id=>one('dialog').textContent.includes(id)))
      throw Error('verification review omitted destination')
    click('dialog .primary')
    await wait(()=>document.querySelectorAll('dialog .backupRow').length===10)
    const pairs=Array.from(document.querySelectorAll('dialog .backupRow'))
    const counts=Array.from(document.querySelectorAll('dialog .copyCount'))
    if(pairs.filter(row=>row.innerText.includes('Missing')).length!==5||
       !one('dialog').innerText.includes('Shared storage')||counts.length!==5)
      throw Error('multi-target verification mixed results')
    const copyFact=(row,label)=>Array.from(row.querySelectorAll('.fact'))
      .find(f=>f.querySelector('span')?.textContent===label)?.querySelector('bdi')?.textContent
    if(!counts.every(row=>copyFact(row,'Verified vaults')==='2'&&copyFact(row,'Independent copies')==='1')||
       counts.filter(row=>copyFact(row,'Copy goal')==='3'&&copyFact(row,'Additional copies needed')==='2').length!==1)
      throw Error('shared storage incorrectly counted toward copy goal')
    click('dialog .actions button')
    await wait(()=>!one('dialog[open]'))
    manage()
    visibleButton('.trashVault')
    visibleButton('.forget')
    click('.trashVault')
    await review()
    manage()
    visibleButton('.restoreVault')
    visibleButton('.purgeVault')
    if(one('.restoreVault').getBoundingClientRect().bottom>=one('.purgeVault').getBoundingClientRect().top)throw Error('crowded actions')
    click('.restoreVault')
    await review()
    manage()
    visibleButton('.trashVault')
    visibleButton('.forget')
    click('.trashVault')
    await review()
    manage()
    click('.purgeVault')
    await wait(()=>one('.confirmation'))
    visibleButton('.confirmAction')
    visibleButton('dialog .actions button')
    const type=text=>{one('.confirmation').value=text;one('.confirmation').dispatchEvent(new Event('input'))}
    type('wrong')
    if(!one('.confirmAction').disabled)throw Error('unsafe approval')
    type(vaultId)
    await review()
    if(archive())throw Error('vault remains')
    Array.from(document.querySelectorAll('.driveRow')).find(d=>d.innerText.includes(sourceId)).querySelector('.manageDrive').click()
    click('.trashVault')
    await wait(()=>one('.confirmAction'))
    click('dialog details summary')
    await wait(()=>one('dialog pre')?.innerText.includes('.DS_Store'))
    await review()
    Array.from(document.querySelectorAll('.driveRow')).find(d=>d.innerText.includes(sourceId)).querySelector('.manageDrive').click()
    click('.restoreVault')
    await review()
    """
  // Preserve a narrow diagnostic before the outer walkthrough timeout.
  // Never record model details, input values or filesystem paths.
  DispatchQueue.main.asyncAfter(deadline: .now() + 105) {
    let recent = observedOperations.suffix(12).joined(separator: ", ")
    FileHandle.standardError.write(Data("Gallery operations before timeout: \(recent)\n".utf8))
  }
  check(
    """
    await wait(()=>document.querySelectorAll('.tile').length===4)
    click('.theme'); click('.menu button:nth-child(2)')
    await Promise.all(Array.from(document.images).map(i=>i.decode()))
    """
  ) {
    snapshot("light") {
      check(
        "click('.theme');click('.menu button:nth-child(3)');await new Promise(r=>setTimeout(r,250))"
      ) {
        snapshot("dark") {
          check(
            "click('[data-page=sources]');await Promise.all(Array.from(document.images).map(i=>i.decode()))"
          ) {
            snapshot("browse") {
              let saved = URL(fileURLWithPath: CommandLine.arguments[2]).deletingLastPathComponent()
                .appendingPathComponent("home/chat-history/chat-019246fc-8dd0-7a40-8c0e-b878580cd080.json")
              func savedDate() -> Date? {
                let attributes = try? FileManager.default.attributesOfItem(atPath: saved.path)
                return attributes?[.modificationDate] as? Date
              }
              guard let before = try? Data(contentsOf: saved), let modified = savedDate() else { exit(7) }
              check(profile, arguments: [
                "pendingID": ProcessInfo.processInfo.environment["RLQ_PENDING_ID"] ?? ""
              ]) {
                if requireJob {
                  let decisions = observedOperations.filter { ["declinereview", "decline"].contains($0) }
                  guard decisions == ["declinereview", "declinereview", "decline"] else { exit(10) }
                  FileHandle.standardError.write(Data("Native pending request cancellation and refusal passed\n".utf8))
                }
                // Changing future history preferences must leave saved conversations intact.
                guard (try? Data(contentsOf: saved)) == before, savedDate() == modified else { exit(8) }
                let start = observedOperations.count
                check(inspectAll) {
                  guard Array(observedOperations.dropFirst(start)) == ["inspectall", "inspect"]
                  else { print(observedOperations.dropFirst(start)); exit(10) }
                  let environment = ProcessInfo.processInfo.environment
                  check("click('[data-page=models]');" + flows, arguments: [
                    "expectedOffline": environment["RELIQUARY_OFFLINE"] == "1",
                    "observerKey": environment["RLQ_TEST_OBSERVER"] ?? "",
                    "historyDigest": environment["RLQ_TEST_DIGEST"] ?? "",
                  ]) {
                    try? host.input.fileHandleForWriting.close()
                    host.process.waitUntilExit()
                    guard host.process.terminationStatus == 0 else { exit(4) }
                    guard observedOperations.filter({ $0 == "reviewalerts" }).count == 5,
                      !observedOperations.contains("checksources")
                    else { print(observedOperations); exit(10) }
                    print("Native gallery checks passed")
                    exit(0)
                  }
                }
              }
            }
          }
        }
      }
    }
  }
}
final class Resize: NSObject, WKScriptMessageHandlerWithReply {
  func userContentController(
    _ controller: WKUserContentController, didReceive message: WKScriptMessage,
    replyHandler: @escaping (Any?, String?) -> Void
  ) {
    if let width = message.body as? Int {
      host.window.setContentSize(NSSize(width: width, height: 820))
    }
    replyHandler(true, nil)
  }
}
host.web.configuration.userContentController.addScriptMessageHandler(
  Resize(), contentWorld: .page, name: "resize")
var picks = 0
var helperPicks = 0
host.pickHelperEvidence = {
  helperPicks += 1
  if helperPicks == 1 { return nil }
  guard helperPicks == 2 else { exit(10) }
  return ProcessInfo.processInfo.environment["RLQ_TEST_EVALUATION"]
}
var recordPicks = 0
host.pickEngineRecord = {
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--repair-runtime",
    let home = ProcessInfo.processInfo.environment["RELIQUARY_HOME"] {
    recordPicks += 1
    return URL(fileURLWithPath: home).deletingLastPathComponent().deletingLastPathComponent()
      .appendingPathComponent("independent-records/export.json").path
  }
  guard CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--install-runtime" else { exit(10) }
  recordPicks += 1
  if recordPicks == 1 { return nil }
  return URL(fileURLWithPath: CommandLine.arguments[3]).appendingPathComponent("source.json").path
}
var fetchMessages = [String]()
host.pickFetch = { message in
  guard CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--install-runtime",
    !message.isEmpty else { exit(10) }
  fetchMessages.append(message)
  switch fetchMessages.count {
  case 1: return nil
  case 2:
    guard message == fetchMessages[0] else { exit(10) }
    return CommandLine.arguments[3]
  case 3:
    guard message != fetchMessages[0] else { exit(10) }
    return nil
  default:
    let records = fetchMessages.count.isMultiple(of: 2)
    guard message == fetchMessages[records ? 0 : 2] else { exit(10) }
    return CommandLine.arguments[records ? 3 : 1]
  }
}
var comparisonPicks = 0
host.pickComparison = {
  comparisonPicks += 1
  guard comparisonPicks == 2, CommandLine.arguments.count == 3 else { return nil }
  return URL(fileURLWithPath: CommandLine.arguments[2]).deletingLastPathComponent()
    .appendingPathComponent("private-example.yaml").path
}
host.pickPack = {
  guard CommandLine.arguments.count == 3 else { return nil }
  return URL(fileURLWithPath: CommandLine.arguments[2]).deletingLastPathComponent()
    .appendingPathComponent("example.toml").path
}
host.pick = {
  picks += 1
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--drill-export" {
    guard picks <= 3 else { exit(10) }
    return picks == 1 ? nil : CommandLine.arguments[4]
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--runtime-plan" {
    guard CommandLine.arguments[5] == "folder", picks <= 2 else { exit(10) }
    return picks == 1 ? nil : CommandLine.arguments[3]
  }
  if let path = ProcessInfo.processInfo.environment["RLQ_TEST_MATRIX"] {
    return (picks == 2 || picks == 4) ? path : nil
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--shrink-output" {
    let path = CommandLine.arguments[3]
    switch picks {
    case 1, 4, 7: return nil
    case 2: return path + "-disconnected"
    case 3, 5: return path
    case 6, 8, 9: return path + "-matrix"
    default: exit(10)
    }
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--conversion",
    let home = ProcessInfo.processInfo.environment["RELIQUARY_HOME"] {
    return URL(fileURLWithPath: home).deletingLastPathComponent().appendingPathComponent("kit").path
  }
  if CommandLine.arguments.count == 5, trialImports[CommandLine.arguments[2]] != nil || ["--qwen25-journey", "--qwen35-journey", "--qwen35-catalog-journey", "--deepseek-journey"].contains(CommandLine.arguments[2]) {
    guard picks == 1 else { return nil }
    return CommandLine.arguments[3]
  }
  if CommandLine.arguments.count == 5, ["--ollama-chat", "--ollama-memory", "--ollama-live", "--ollama-qwen", "--ollama-inventory", "--ollama-public"].contains(CommandLine.arguments[2]) {
    let maxPicks = ["--ollama-chat": 6, "--ollama-memory": 3][CommandLine.arguments[2]] ?? 2
    guard picks <= maxPicks else { return nil }
    return CommandLine.arguments[3]
  }
  if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--ollama-receipt" {
    guard picks == 1 || (picks == 3 && ProcessInfo.processInfo.environment["RLQ_RECOVERY_TRIAL"] != nil)
    else { return nil }
    return CommandLine.arguments[3]
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--ollama-review" {
    guard picks <= 3 else { return nil }
    return CommandLine.arguments[3]
  }
  if CommandLine.arguments.count == 5, ["--provider-loaded", "--provider-direct"].contains(CommandLine.arguments[2]) {
    guard picks <= 7 else { return nil }
    return CommandLine.arguments[3]
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--provider-search" {
    guard picks <= 4 else { return nil }
    return CommandLine.arguments[3]
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--providers" {
    if picks == 4 { return nil }
    if picks == 5 {
      return URL(fileURLWithPath: CommandLine.arguments[4]).appendingPathComponent("publisher/trial").path
    }
    guard picks <= 3 else { return nil }
    return CommandLine.arguments[picks == 3 ? 4 : 3]
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--chat-import" {
    return CommandLine.arguments[picks == 1 ? 3 : 4]
  }
  if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--install-runtime" {
    let source = URL(fileURLWithPath: CommandLine.arguments[3])
    if picks > 9 { return picks == 10 ? nil : source.path }
    if picks > 2 {
      return picks == 3 ? nil : source.deletingLastPathComponent().appendingPathComponent("recovery-output").path
    }
    let engines = source.deletingLastPathComponent().appendingPathComponent("vault/engines")
    guard !FileManager.default.fileExists(atPath: engines.path) else { exit(10) }
    return source.path
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--kits" {
    return CommandLine.arguments[3]
  }
  if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--arrival" {
    guard picks <= 4 else { exit(10) }
    return CommandLine.arguments[picks == 1 ? 3 : 4]
  }
  if CommandLine.arguments.count == 7, CommandLine.arguments[2] == "--adopt" {
    guard picks <= 2 else { exit(10) }
    return picks == 1 ? nil : CommandLine.arguments[6]
  }
  if CommandLine.arguments.count == 9, CommandLine.arguments[2] == "--vault-evidence" {
    guard picks <= 5 else { exit(10) }
    // Evidence, primary vault, backup vault, cancelled donor, sealed donor.
    return picks == 4 ? nil : CommandLine.arguments[picks == 5 ? 8 : 4 + picks]
  }
  if CommandLine.arguments.count == 8, CommandLine.arguments[2] == "--emergency" {
    guard picks <= 5 else { return nil }
    return CommandLine.arguments[picks == 4 ? 6 : picks >= 3 ? 7 : 3 + picks]
  }
  if CommandLine.arguments.count == 6, CommandLine.arguments[2] == "--tails" {
    return CommandLine.arguments[4]
  }
  guard CommandLine.arguments.count == 3 else { return nil }
  let source = URL(fileURLWithPath: CommandLine.arguments[2])
  let parent = source.deletingLastPathComponent()
  if picks == 5 {
    return (try? FileManager.default.contentsOfDirectory(at: parent, includingPropertiesForKeys: nil))?
      .first(where: { $0.lastPathComponent.hasPrefix("recovery-") })?.path
  }
  return picks <= 2 ? source.path : parent.path
}
host.window.setContentSize(NSSize(width: 1440, height: 820))
// Exercise drill startup during navigation rather than relying on a warm page.
if CommandLine.arguments.count == 5, CommandLine.arguments[2] == "--drill-export" {
  DispatchQueue.main.async { smoke(host) }
} else {
  DispatchQueue.main.asyncAfter(deadline: .now() + 1) { smoke(host) }
}
