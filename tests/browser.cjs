// Real browser, fresh temporary profile, one local origin and disposable test weights or synthetic chat.
const {chromium} = require("playwright");
const assert = require("node:assert/strict");
const fs = require("node:fs");
async function test() {
    const link = fs.readFileSync(0,"utf8");
    const qwen = process.env.RLQ_TEST_QWEN === "1";
    const live = process.env.RLQ_TEST_LIVE === "1";
    assert(/^http:\/\/127\.0\.0\.1:[0-9]+\/#[0-9a-f]{64}$/.test(link));
    const {origin, hostname} = new URL(link);
    assert.equal(hostname,"127.0.0.1");
    const browser = await chromium.launch({
        executablePath:process.env.RLQ_TEST_CHROME, headless:true, chromiumSandbox:true,
        args:["--disable-background-networking","--disable-component-update","--disable-sync",
              "--no-first-run","--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"]
    });
    try {
        const context=await browser.newContext({serviceWorkers:"block"});
        const external=[];
        await context.route("**/*",route=>{
            if(new URL(route.request().url()).origin===origin)return route.continue();
            external.push(true);
            return route.abort();
        });
        const page=await context.newPage();
        page.setDefaultTimeout(live ? 30000 : 7000);
        const statuses=[];
        page.on("response",res=>{
            const url=new URL(res.url());
            if(url.pathname.startsWith("/chat/")){
                const h=res.request().headers();
                statuses.push([res.status(),h.origin===origin,!!h.referer]);
            }
        });
        await page.goto(link);
        await page.waitForSelector("#prompt:enabled");
        assert.equal(page.url(),origin+"/");
        assert.equal(await page.evaluate(()=>document.cookie),"");
        const [cookie]=await context.cookies();
        assert(cookie.httpOnly && cookie.sameSite==="Strict" && cookie.path==="/chat");
        const history=process.env.RLQ_TEST_HISTORY==="1";
        assert.equal(await page.isVisible("#history"),history);
        assert.equal(await page.isDisabled("#save"),true);
        // An invalid draft must stay editable without reaching the provider.
        const badDraft="sample\u202eprivate";
        const prior=statuses.length;
        await page.fill("#prompt",badDraft);
        await page.click("#send");
        await page.waitForSelector("#invalid:not([hidden])");
        assert.equal(await page.inputValue("#prompt"),badDraft);
        assert.equal(await page.locator("#messages p").count(),0);
        assert.equal(statuses.length,prior);
        const question="What is the capital of France? Reply with just the city name.";
        async function checkQwen(){
            assert(live && !history);
            await page.fill("#prompt",question);
            await page.click("#send");
            await page.waitForSelector("#prompt:enabled");
            const turns=await page.locator("#messages p").allTextContents();
            assert(turns.length===2 && turns[0]===question && /\bParis\b/i.test(turns[1]));
            assert.equal(await page.locator("#messages img").count(),0);
        }
        if(qwen){
            await checkQwen();
        }else{
            await page.fill("#prompt","sample");
            await page.click("#send");
            await page.waitForSelector("#prompt:enabled");
            assert.equal(await page.locator("#messages").textContent(),live?"sampleA":"sample\ufeff<img src=x>hello");
            assert.equal(await page.locator("#messages img").count(),0);
            await page.fill("#prompt","second");
            await page.click("#send");
            await page.waitForSelector("#prompt:enabled");
            assert.equal(await page.locator("#messages p").count(),4);
            if(live)assert.deepEqual(await page.locator("#messages p").allTextContents(),["sample","A","second","A"]);
        }
        if(history){
            await page.click("#save");
            await page.waitForSelector("#saved:not([hidden])");
            assert.equal(await page.isDisabled("#save"),true);
        }
        await page.click("#clear");
        assert.equal(await page.isVisible("#saved"),false);
        assert.equal(await page.isDisabled("#save"),true);
        assert.equal(await page.locator("#messages").textContent(),"");
        if(qwen)await checkQwen();
        else{
            await page.fill("#prompt","reset");
            await page.click("#send");
            await page.waitForSelector("#prompt:enabled");
            assert.equal(await page.locator("#messages p").count(),2);
            if(live)assert.deepEqual(await page.locator("#messages p").allTextContents(),["reset","A"]);
        }
        if(live){
            await page.fill("#prompt","unsent draft");
            await page.click("#close");
            await page.waitForSelector("#closed:not([hidden])");
            assert.equal(await page.locator("#messages").textContent(),"");
            assert.equal(await page.inputValue("#prompt"),"");
            for(const id of ["prompt","send","clear","close","save"])
                assert(await page.isDisabled("#"+id));
            assert.equal((await context.cookies()).length,0);
        }else{
            await page.goto(link);
            await page.reload();
            await page.waitForSelector("#failure:not([hidden])");
        }
        const expected=[204,200,...(qwen?[]:[200]),...(history?[204]:[]),200,live?204:403];
        assert.deepEqual(statuses,expected.map(code=>[code,true,false]));
        assert.equal(external.length,0);
    } finally {
        await browser.close();
    }
}
// Never log a URL, ticket or browser trace.
test().catch(error=>{console.error("Private browser test failed",error.name);process.exitCode=1;});
