// Compiled only by gallery-smoke.py with an isolated profile and fixtures.
func smoke(_ host: Host) {
  let web = host.web!
  let dir = URL(fileURLWithPath: CommandLine.arguments[1])
  func check(_ body: String, _ next: @escaping () -> Void) {
    web.callAsyncJavaScript(
      """
      const wait=async f=>{
          for(let i=0;i<500;i++){
              if(f())return
              await new Promise(r=>setTimeout(r,50))
          }
          throw Error(document.body.innerText.slice(0,300))
      }
      const one=s=>document.querySelector(s)
      const click=s=>one(s).click()
      \(body)
      return true
      """, arguments: [:], in: nil, in: .page
    ) { result in
      switch result {
      case .success: next()
      case .failure(let error):
        print(error)
        exit(1)
      }
    }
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
  if CommandLine.arguments.count == 2 {
    let browse = """
      await wait(()=>document.querySelectorAll('.tile').length===108)
      if(new Set(Array.from(document.images, i=>i.src)).size!==4)throw Error('cover cache')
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
      search('chat alpine')
      if(document.querySelectorAll('.tile').length!==1||one('.model').textContent!=='alpine-chat')throw Error('terms')
      click('.model')
      if(!one('dialog .identity')||one('dialog .identity').open)throw Error('details')
      click('dialog .identity summary')
      click('dialog .actions button')
      search('missing-demo-name')
      if(!one('.empty'))throw Error('empty')
      click('.empty button')
      click('.subhead button')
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
    check("""
      await wait(()=>document.querySelectorAll('.tile').length===108)
      click('.theme');click('.menu button:nth-child(2)')
      """ + "\n" + browse) {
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
  let flows = """
    for(const width of [1440,1024,768,360]) {
        await window.webkit.messageHandlers.resize.postMessage(width)
        await wait(()=>innerWidth===width)
        if(document.documentElement.scrollWidth>width)throw Error('overflow '+width)
    }
    await window.webkit.messageHandlers.resize.postMessage(1440)
    await wait(()=>innerWidth===1440)
    const search=one('input[type=search]')
    search.value='luna'
    search.dispatchEvent(new Event('input'))
    if(document.querySelectorAll('.tile').length!==1)throw Error('filter')
    click('.more')
    one('.menu button').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))
    if(one('.menu') || document.activeElement!==one('.more'))throw Error('focus')
    click('.cover')
    click('dialog .primary')
    await wait(()=>one('dialog details'))
    if(!one('dialog strong')) throw Error('check')
    click('dialog button')
    click('nav button:nth-child(2)')
    await wait(()=>one('.driveRow'))
    click('nav button:first-child')
    click('.title .primary')
    await wait(()=>one('dialog details') && one('dialog .primary'))
    if(!one('dialog').innerText.includes('silver-pine'))throw Error('review')
    click('dialog .actions button:first-child')
    await wait(()=>!one('dialog[open]'))
    await new Promise(r=>setTimeout(r,150))
    click('.title .primary')
    await wait(()=>one('dialog[open] details') && one('dialog .primary'))
    click('dialog .primary')
    await wait(()=>one('dialog[open] details') && !one('dialog .primary'))
    click('dialog .actions button')
    await wait(()=>document.querySelectorAll('.tile').length===5 && !one('dialog[open]'))
    click('nav button:nth-child(2)')
    click('main .actions .primary')
    await wait(()=>one('dialog .rename'))
    click('dialog .primary')
    if(!one('dialog .error').textContent)throw Error('name validation')
    one('dialog .rename').value='Archive'
    click('dialog .primary')
    await wait(()=>one('dialog details') && one('dialog .primary'))
    click('dialog .primary')
    await wait(()=>one('dialog[open] details') && !one('dialog .primary'))
    click('dialog .actions button')
    await wait(()=>one('.empty') && !one('dialog[open]'))
    click('nav button:nth-child(2)')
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
    """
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
          check(flows) {
            try? host.input.fileHandleForWriting.close()
            host.process.waitUntilExit()
            guard host.process.terminationStatus == 0 else { exit(4) }
            print("Native gallery checks passed")
            exit(0)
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
host.pick = {
  picks += 1
  guard CommandLine.arguments.count==3 else {return nil}
  let source = URL(fileURLWithPath: CommandLine.arguments[2])
  return picks <= 2 ? source.path : source.deletingLastPathComponent().path
}
host.window.setContentSize(NSSize(width: 1440, height: 820))
DispatchQueue.main.asyncAfter(deadline: .now() + 1) { smoke(host) }
