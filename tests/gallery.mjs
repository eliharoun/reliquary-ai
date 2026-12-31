import test from 'node:test'
import assert from 'node:assert/strict'
import { folderSaveMatches, inventory, search, notice, safe, savedReceiptMatches, savedModel,
  savedRuntimeDrive, packReviewMatches, packReceiptMatches, savedProviderEligible,
  savedProviderState, savedProviderWeight, savedPackState } from '../desktop/library.mjs'
import { inspectAllScope, inspectAllResults, inspectAllCurrent, backupSummary } from '../desktop/library.mjs'
import { adoptionMatches, adoptionReceiptMatches } from '../desktop/library.mjs'
import { validRecordReport, recordDrive } from '../desktop/library.mjs'
import { approvalPageMatches, clientInstallMatches, clientInstallPhrase, clientInstallReceipt } from '../desktop/jobs.mjs'
import { clientChangeMatches, clientChangePhrase, clientChangeReceipt, transferUsageMatches } from '../desktop/jobs.mjs'
import { sourceAlertState, alertPlanMatches, alertReceiptMatches } from '../desktop/sources.mjs'
import { drillExportMatches, drillSavedMatches, fitPlanMatches, fitReceiptModels, fitCopyMatches } from '../desktop/readiness.mjs'

const evidenceVault = '0193a000-1111-7000-8000-1111ccdd1234'
const evidenceDigest = 'a'.repeat(64)
const evidencePin = {vault:evidenceVault,model:evidenceVault.replace('1234','5678'),
  fingerprint:'b'.repeat(64),record:'c'.repeat(64),content:'d'.repeat(64)}
const evidenceReport = {pin:evidencePin,identity_sha256:evidenceDigest,signature_valid:true,
  identity_confirmed:false}
const matchedEvidence = {...evidenceReport,reference_matches:true}

test('exported evidence distinguishes a valid signature from an independent reference match', () => {
  assert.equal(validRecordReport(evidenceReport,''),true)
  assert.equal(validRecordReport(matchedEvidence,evidenceDigest),true)
  assert.ok(!validRecordReport(evidenceReport,evidenceDigest))
  assert.ok(!validRecordReport(matchedEvidence,''))
  for (const expected of [null,undefined,0,false,[evidenceDigest],evidenceDigest.toUpperCase(),
    'f'.repeat(64),evidenceDigest.slice(1),evidenceDigest+' ',evidenceDigest+'\n'])
    assert.ok(!validRecordReport(matchedEvidence,expected))
  for (const reference_matches of [null,undefined,false,0,1,'true']) {
    const report = {...evidenceReport,reference_matches}
    assert.ok(!validRecordReport(report,''))
    assert.ok(!validRecordReport(report,evidenceDigest))
  }
  for (const [report,expected] of [[evidenceReport,''],[matchedEvidence,evidenceDigest]]) {
    for (const bad of [null,undefined,false,[],{}]) assert.ok(!validRecordReport(bad,expected))
    for (const field of Object.keys(report)) {
      const missing = {...report}
      delete missing[field]
      assert.ok(!validRecordReport(missing,expected))
    }
    for (const patch of [{pin:null},{pin:[]},{identity_confirmed:true},{identity_confirmed:0},
      {signature_valid:false},{signature_valid:1},{path:'/private'},{vault_id:evidenceVault}])
      assert.ok(!validRecordReport({...report,...patch},expected))
    const checkPin = pin => validRecordReport({...report,pin},expected)
    assert.ok(!checkPin({...evidencePin,model:evidenceVault}))
    assert.ok(!checkPin({...evidencePin,source:'/private'}))
    for (const field of Object.keys(evidencePin)) {
      const missing = {...evidencePin}
      delete missing[field]
      assert.ok(!checkPin(missing))
    }
    for (const bad of [null,0,[evidenceVault],evidenceVault.toUpperCase(),evidenceVault+' ',
      evidenceVault.replace('-7000','-4000'),evidenceVault.replace('-8000','-c000')]) {
      for (const field of ['model','vault']) assert.ok(!checkPin({...evidencePin,[field]:bad}))
    }
    for (const bad of [null,0,[evidenceDigest],'0'.repeat(63),'0'.repeat(65),'g'.repeat(64),
      evidenceDigest.toUpperCase(),evidenceDigest+'\n']) {
      assert.ok(!validRecordReport({...report,identity_sha256:bad},expected))
      for (const field of ['fingerprint','record','content'])
        assert.ok(!checkPin({...evidencePin,[field]:bad}))
    }
  }
})

test('only a matched reference selects one connected registered evidence vault', () => {
  const d = {id:evidenceVault,path:'/Volumes/Library A',free:0,trashed:false,purging:false}
  const other = {...d,id:evidencePin.model,path:'/Volumes/Other'}
  const select = drives => recordDrive(matchedEvidence,evidenceDigest,drives)
  assert.equal(select([other,d]),d)
  const full = {...d,free:Number.MAX_SAFE_INTEGER}
  assert.equal(select([full]),full)
  for (const drives of [null,{},[],[other],[d,d],[d,{...d,path:'/another'}],
    [{...d,free:null},d],[d,{...d,trashed:true}]]) assert.ok(!select(drives))
  for (const patch of [{id:other.id},{path:null},{path:''},{path:'relative'},{trashed:true},
    {trashed:undefined},{trashed:0},{purging:true},{purging:undefined},{purging:'false'},
    {free:null},{free:'10'},{free:-1},{free:1.5},{free:NaN},{free:Number.MAX_SAFE_INTEGER+1}])
    assert.ok(!select([{...d,...patch}]))
  for (const report of [null,evidenceReport,{...matchedEvidence,signature_valid:false},
    {...matchedEvidence,identity_confirmed:true},{...matchedEvidence,path:d.path}])
    assert.ok(!recordDrive(report,evidenceDigest,[d]))
  assert.ok(!recordDrive(evidenceReport,'',[d]))
  assert.ok(!recordDrive(matchedEvidence,'',[d]))
  assert.ok(!recordDrive(matchedEvidence,'d'.repeat(64),[d]))
})

test('remembered fit opens only the exact confirmed copy after a fresh vault lookup', () => {
  const drive = {id:evidenceVault,path:'/vault'}
  const plan = {plan_id:evidenceVault.replace('1234','abcd'),vault_id:drive.id,plan_hash:evidenceDigest,
    input:{action:'remember_fit'},destination:'RELIQUARY_HOME/drives.json',caller:'desktop',offline:true,
    network:false,execution:false,disclosure:false,permanent:false,created_at:100,expires_at:400}
  assert.ok(fitPlanMatches(plan,drive.id,false,100))
  for (const now of [99,400,401]) assert.ok(!fitPlanMatches(plan,drive.id,false,now))
  for (const invalid of [{caller:'cli'},{offline:false},{network:true},{execution:true},{disclosure:true},
    {permanent:true},{destination:'/vault'},{vault_id:plan.plan_id},{input:{action:'clear_fit'}},
    {input:{...plan.input,model:evidencePin.model}},{plan_hash:'bad'}])
    assert.ok(!fitPlanMatches({...plan,...invalid},drive.id,false,200))
  const m = {id:evidencePin.model,content_id:evidenceDigest,name:'Alias',originalName:'Same',location:'a',confirmed:true}
  const another = {...m,id:m.id.replace('5678','9876'),location:'b'}
  const held = {id:drive.id,models:[another,m],groups:[]}
  const item = copy => ({name:copy.originalName,model_id:copy.id,content_id:copy.content_id})
  const base = {operation_id:plan.plan_id,vault_id:drive.id,model_id:null}
  const receipt = {...base,newly_fitting:['Same'],fitting_models:[item(m)]}
  const selected = (patch, collection = held) => fitReceiptModels({...receipt,...patch},plan,collection,false)
  assert.deepEqual(selected({}),[m])
  assert.deepEqual(selected({newly_fitting:['Same','Same'],fitting_models:[item(m),item(another)]}),[m,another])
  assert.deepEqual(fitReceiptModels({...base,newly_fitting:[]},plan,held,false),[])
  const clear = {...plan,input:{action:'clear_fit'}}
  assert.ok(fitPlanMatches(clear,drive.id,true,200))
  assert.deepEqual(fitReceiptModels(base,clear,held,true),[])
  assert.equal(fitReceiptModels(receipt,clear,held,true),null)
  for (const patch of [{operation_id:m.id},{vault_id:m.id},{model_id:m.id},{newly_fitting:[]},
    {newly_fitting:['Alias']},{fitting_models:null},{fitting_models:[]},
    {newly_fitting:['Same','Same'],fitting_models:[item(m),item(m)]},
    {fitting_models:[{...item(m),content_id:'b'.repeat(64)}]},{fitting_models:[{...item(m),extra:true}]}])
    assert.equal(selected(patch),null)
  for (const models of [[another],[m,m],[{...m,confirmed:false}],[{...m,location:null}]])
    assert.equal(selected({},{...held,models}),null)
  const copy = savedModel(inventory(held),m.id)
  assert.ok(fitCopyMatches(drive,m,{...drive},copy))
  for (const both of [{location:null},{location:''},{name:'',originalName:''},{id:drive.id}])
    assert.equal(fitCopyMatches(drive,{...m,...both},drive,{...copy,...both}),false)
  assert.equal(fitCopyMatches({id:drive.id},m,{id:drive.id},copy),false)
  assert.equal(savedModel(inventory({...held,models:[m,m]}),m.id),null)
  for (const patch of [{id:another.id},{location:'b'},{confirmed:false},{content_id:'b'.repeat(64)},
    {originalName:'changed'}]) assert.ok(!fitCopyMatches(drive,m,drive,{...copy,...patch}))
  for (const changed of [null,{...drive,path:'/elsewhere'},{...drive,id:m.id}])
    assert.ok(!fitCopyMatches(drive,m,changed,copy))
})

test('drill export binds the displayed result and a fresh folder in the selected destination', () => {
  const drive = {id:'0193a000-1111-7000-8000-1111ccdd1234',path:'/vault'}
  const id = drive.id.replace('1234','abcd')
  const row = {model_id:id.replace('abcd','9876'),execution:false,history:false,status:'archive_only'}
  const failed = {...row,model_id:'',status:'failed_verification'}
  const report = {offline:true,isolation_verified:false,capability_passes:0,protection:'missing',
    recovery_kit:'missing',isolation:{application_offline:true,method:'none'},outcomes:[row,failed]}
  const plan = {id,vault_id:drive.id,folder:'drill-'+id,bytes:16384,hash:'1'.repeat(64),external:false,
    report:{...report,isolation:{method:'none',application_offline:true},outcomes:[{...row},{...failed}]}}
  const matches = patch => drillExportMatches({...plan,...patch},drive,report,false)
  assert.ok(matches({}))
  for (const patch of [{id:drive.id},{id:'abc'},{folder:'../'+plan.folder},{vault_id:id},{hash:'g'.repeat(64)},
    {bytes:0},{bytes:-1},{bytes:1.1},{bytes:Number.MAX_SAFE_INTEGER+1},{external:true},{destination:drive.path},
    {report:null},{report:{...report,protection:'enforced'}},{report:{...report,outcomes:[failed,row]}},
    {report:{...report,outcomes:[row]}},{report:{...report,outcomes:[{...row,execution:true},failed]}},
    {report:{...report,isolation:{...report.isolation,method:'other'}}},{report:{...report,extra:true}}])
    assert.ok(!matches(patch))
  const external = {...plan,external:true,destination:'/private/reports'}
  assert.ok(drillExportMatches(external,drive,report,true))
  assert.ok(!drillExportMatches(plan,drive,report,true))
  for (const destination of [null,'','relative','/x/../y',drive.path,drive.path+'/sub','/x\n/y'])
    assert.ok(!drillExportMatches({...external,destination},drive,report,true))
  const receipt = {saved:true,folder:plan.folder}
  assert.ok(drillSavedMatches(receipt,plan))
  for (const patch of [{saved:false},{saved:'true'},{folder:'drill-'+drive.id},{path:'/private'}])
    assert.ok(!drillSavedMatches({...receipt,...patch},plan))
})
import { validAlternative, webPlanMatches } from '../desktop/library.mjs'
import { canReopenWeb } from '../desktop/sources.mjs'
import { disclosureMatches } from '../desktop/jobs.mjs'
import { reportPageMatches, reportPhrase, reportReviewMatches, reportReceiptMatches } from '../desktop/jobs.mjs'
import { reportLocationFields, reportLocationStatus } from '../desktop/jobs.mjs'
import { approvalEstimateMatches, declineReviewMatches, declineFields } from '../desktop/jobs.mjs'

test('Finder receives only a verified reference and the renderer requires a bare boolean outcome', () => {
  const row = {id:'a'.repeat(64),state:'saved',bytes:1}
  for (const state of ['saved','trashed'])
    assert.deepEqual(reportLocationFields({...row,state}),{id:row.id,state})
  assert.equal(reportLocationFields(null),null)
  for (const patch of [{id:'../folder'},{state:'purging'},{state:'unknown'},{bytes:0},
    {path:'/private'},{date:0},{action:'purge'}]) assert.equal(reportLocationFields({...row,...patch}),null)
  assert.equal(reportLocationStatus(true),'reportRevealed')
  assert.equal(reportLocationStatus(false),'reportRevealCancelled')
  for (const outcome of ['true',0,1,null,undefined,'/private',{path:'/private'},{result:true}])
    assert.equal(reportLocationStatus(outcome),null)
})

test('comparison report lists allow only bounded ordered references, sizes and lifecycle states', () => {
  const entry = (n,state='saved') => ({id:n.toString(16).padStart(64,'0'),state,bytes:67108864})
  const reports = Array.from({length:16},(_,i) => entry(i))
  const page = {offset:0,next_offset:16,reports,unavailable:0}
  assert.ok(reportPageMatches(page,0))
  assert.ok(reportPageMatches({offset:16,next_offset:null,reports:[],unavailable:0},16))
  assert.ok(reportPageMatches({...page,reports:[],unavailable:16},0))
  assert.ok(reportPageMatches({...page,reports:[entry(0,'trashed'),entry(1,'purging')],unavailable:14},0))
  for (const offset of [-16,1,'0',null,100016,NaN])
    assert.ok(!reportPageMatches({...page,offset,next_offset:null},offset))
  for (const patch of [{offset:16},{next_offset:32},{next_offset:'16'},{unavailable:-1},
    {unavailable:1},{unavailable:0.5},{reports:null},{reports:[...reports,entry(16)]},
    {reports:[...reports].reverse()},{reports:[...reports.slice(0,15),entry(14)]},{path:'/private'}])
    assert.ok(!reportPageMatches({...page,...patch},0))
  for (const patch of [{id:'A'.repeat(64)},{id:'opaque'},{state:'other'},{state:'__proto__'},
    {bytes:0},{bytes:67108865},{bytes:0.1},{bytes:'32'},{path:'/private'},{timestamp:0},{report:{}}])
    assert.ok(!reportPageMatches({...page,reports:[{...entry(0),...patch},...reports.slice(1)]},0))
})

test('comparison reports consume only a matching transition, never purge a saved report', () => {
  const id = 'a'.repeat(64)
  for (const state of ['saved','trashed','purging']) {
    const row = {id,state,bytes:10}
    for (const action of ['trash','restore','purge','delete','PURGE','constructor']) {
      const permitted = state === 'saved' ? action === 'trash' :
        action === 'purge' || (state === 'trashed' && action === 'restore')
      const p = {...row,action,hash:'b'.repeat(64)}
      assert.equal(reportPhrase(row,action),permitted ? action.toUpperCase()+' '+id : null)
      assert.equal(reportReviewMatches(p,row,action),permitted)
      assert.equal(reportReceiptMatches({id,action,done:true},p),permitted)
      if (!permitted) continue
      for (const patch of [{id:'c'.repeat(64)},{action:'other'},{bytes:11},{state:'other'},
        {hash:'g'.repeat(64)},{prompt:'secret'},{title:'secret'}])
        assert.ok(!reportReviewMatches({...p,...patch},row,action))
      for (const patch of [{id:'c'.repeat(64)},{action:'other'},{done:false},{done:1},{path:'secret'}])
        assert.ok(!reportReceiptMatches({id,action,done:true,...patch},p))
    }
  }
})

test('external helper previews stay offline, unqualified, and limited to the exact selected inspection scope', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const tools = ['list_models','list_drives','check_fit','plan_check','plan_remove','plan_set','plan_shrink']
  for (const [provider,version] of [['codex','0.138.0'],['claude','2.1.153']]) {
    for (const inventory of [true,false]) {
      const fields = {drive,provider,inventory:String(inventory)}
      const result = {vault_id:drive,provider,client_version:version,inventory,
        alternatives:['ollama','lmstudio'],permitted:inventory ? tools : [],
        qualified:false,disclosed:false,execution:false,external:true,offline:true,
        recipient:null,max_turns:6,review_each_turn:true}
      assert.ok(disclosureMatches(result,fields))
      for (const key of Object.keys(result)) {
        const copy = {...result}
        delete copy[key]
        assert.ok(!disclosureMatches(copy,fields),key)
      }
      for (const extra of [{vault_id:drive.replace('1234','abcd')},{provider:'other'},{client_version:'2.1.358'},
        {execution:true},{qualified:true},{external:false},{disclosed:true},{offline:false},{recipient:'unknown'},
        {inventory:!inventory},{inventory:String(inventory)},{max_turns:7},{review_each_turn:false},
        {prompt:'sample'},{alternatives:['ollama']},{alternatives:['ollama','lmstudio','codex']},
        {permitted:inventory ? [] : tools},{permitted:tools.slice().reverse()},
        {permitted:[...tools,'get_log']},{permitted:[...tools.slice(0,-1),'apply_plan']},
        {permitted:[...tools.slice(0,-1),'list_drives']}])
        assert.ok(!disclosureMatches({...result,...extra},fields))
      for (const extra of [{provider:'claude-code'},{inventory},{inventory:'yes'},{drive:'abc'},{prompt:'test'}])
        assert.ok(!disclosureMatches(result,{...fields,...extra}))
    }
  }
})

test('a missing public file requires its own review, URL binding and web archive receipt', () => {
  const drive = {id:'0193a000-1111-7000-8000-1111ccdd1234',path:'/vault'}
  const alternative = {repo:'synthetic/input',revision:'1'.repeat(40),path:'group/model.bin'}
  const direct = {url:'https://fixture.invalid/separate/model.bin',sha256:'a'.repeat(64),
    limit:'5MB/s',between:'21:00-05:00'}
  const fields = {...direct,...alternative}
  const sourceDigest = 'b'.repeat(64)
  const input = {action:'web',name:'model.bin',file:'model.bin',source_digest:sourceDigest,
    sha256:fields.sha256,limit:fields.limit,between:fields.between}
  const web = {version:1,plan_id:drive.id.replace('1234','abcd'),plan_hash:'c'.repeat(64),
    created_at:1700000000,expires_at:1700001800,caller:'desktop',vault_id:drive.id,
    private_context:'d'.repeat(64),baseline:'e'.repeat(64),device:1,directory:2,
    effect:'costly',offline:false,destination:drive.path,network:true,execution:false,
    trust_change:false,disclosure:false,permanent:false,copy_bytes:10,download_bytes:10,files:[],
    web_retry_bytes:10,peak_bytes:2**26+40,free_bytes:2**32,input}
  const p = {...web,input:{...input,alternative}}
  const expected = {fields,drive,sourceDigest}
  const out = {operation_id:p.plan_id,vault_id:drive.id,model_id:drive.id.replace('1234','5678')}
  assert.ok(validAlternative(fields))
  assert.ok(webPlanMatches(p,'alternative',fields,drive,sourceDigest))
  assert.ok(webPlanMatches(web,'direct',direct,drive,sourceDigest))
  assert.ok(!webPlanMatches(p,'direct',direct,drive,sourceDigest))
  assert.ok(!webPlanMatches(web,'alternative',fields,drive,sourceDigest))
  assert.ok(!webPlanMatches(p,'alternative',fields,drive,fields.sha256))
  assert.ok(!webPlanMatches(p,'alternative',fields,drive,undefined))
  for (const [op,plan,form] of [['direct',web,direct],['alternative',p,fields]]) {
    const reopen = (error, active = drive, offline = false, edited = form, operation = op) =>
      canReopenWeb(operation, drive, active, offline, error,
        () => webPlanMatches(plan, op, edited, drive, sourceDigest))
    for (const error of ['TRANSFER_PAUSED','CANCELLED']) {
      assert.equal(reopen(error),true)
      for (const other of [null,{...drive},{id:out.model_id}])
        assert.equal(reopen(error,other),false)
      for (const state of [true,null,0,'false'])
        assert.equal(reopen(error,drive,state),false)
      for (const change of [{sha256:'f'.repeat(64)},{limit:'6MB/s'},{between:'22:00-06:00'},
        {url:form.url+'?token=x'},{repo:'another/repo'}])
        assert.equal(reopen(error,drive,false,{...form,...change}),false)
      assert.equal(reopen(error,drive,false,form,'hub'),false)
    }
    for (const error of ['PLAN_CHANGED','SOURCE_RESTRICTED','PLAN_USED','CHECK_INCOMPLETE',null])
      assert.equal(reopen(error),false)
  }
  assert.ok(savedReceiptMatches(out,p,drive.id,expected))
  assert.ok(!savedReceiptMatches(out,p,drive.id))
  assert.ok(!savedReceiptMatches(out,web,drive.id,expected))
  assert.ok(!savedReceiptMatches({...out,operation_id:drive.id},p,drive.id,expected))
  for (const change of [{repo:'../input'},{revision:'main'},{path:'../model.bin'},
    {path:'model.gguf'},{path:'group/\u202emodel.bin'},{sha256:undefined},{sha256:'1'},
    {url:direct.url+'?secret=x'},{url:'https://huggingface.co/synthetic/input/resolve/main/model.bin'}])
    assert.ok(!validAlternative({...fields,...change}))
  for (const change of [{repo:'other/input'},{revision:'0'.repeat(40)},{path:'other/model.bin'},
    {limit:'1MB/s'},{between:undefined},{sha256:'e'.repeat(64)}])
    assert.ok(!webPlanMatches(p,'alternative',{...fields,...change},drive,sourceDigest))
  for (const change of [{vault_id:p.plan_id},{destination:'/other'},{download_bytes:11},
    {execution:true},{network:false},{offline:true},{remote:{}},{peak_bytes:0},{web_retry_bytes:0},
    {input:{...p.input,source_digest:'e'.repeat(64)}},{input:{...p.input,file:'other.bin'}},
    {input:{...p.input,alternative:{...alternative,extra:'field'}}}]) {
    assert.ok(!webPlanMatches({...p,...change},'alternative',fields,drive,sourceDigest))
    assert.ok(!savedReceiptMatches(out,{...p,...change},drive.id,expected))
  }
})

test('daily alerts bind a single vault and exact future public disclosures without immediate network use', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const id = drive.replace('1234','abcd')
  for (const state of ['off','on','changed']) {
    assert.equal(sourceAlertState({vault_id:drive,state},drive),state)
    assert.equal(sourceAlertState({vault_id:id,state},drive),null)
  }
  for (const invalid of [undefined,null,{vault_id:drive,state:true},{vault_id:drive,state:'stale'}])
    assert.equal(sourceAlertState(invalid,drive),null)
  const wish = {repo:'example/one',pin:null}
  const pin = {...wish,pin:'a'.repeat(40)}
  const plan = {version:1,plan_id:id,plan_hash:'a'.repeat(64),created_at:1700000000,
    expires_at:1700001800,caller:'desktop',vault_id:drive,effect:'change',offline:true,
    destination:'RELIQUARY_HOME/drives.json',network:false,execution:false,permanent:false,
    trust_change:false,disclosure:true,copy_bytes:0,download_bytes:0,files:[],peak_bytes:0,
    private_context:'b'.repeat(64),baseline:'c'.repeat(64),device:1,directory:2,free_bytes:2**32,
    input:{action:'source_alerts',targets:[wish,pin]}}
  assert.ok(alertPlanMatches(plan,drive,true))
  assert.ok(!alertPlanMatches(plan,drive,false))
  for (const patch of [{vault_id:id},{network:true},{offline:false},{trust_change:true},{execution:true},
    {disclosure:false},{caller:'cli'},{permanent:true},{plan_hash:''},{expires_at:1700001801},
    {destination:'/tmp'},{files:[{}]},{peak_bytes:32},{remote:{}},{input:{...plan.input,action:'sources'}}])
    assert.ok(!alertPlanMatches({...plan,...patch},drive,true))
  for (const targets of [null,[],[wish,wish],[pin,pin],[null],[{...wish,repo:'../one'}],
    [{...pin,pin:'main'}],[{...pin,url:'x'}],Array.from({length:129},(_,i)=>({...wish,repo:'x/a'+i}))])
    assert.ok(!alertPlanMatches({...plan,input:{...plan.input,targets}},drive,true))
  for (const input of [{action:'source_alerts'},{action:'source_alerts',targets:null}]) {
    const revoke = {...plan,input,disclosure:false}
    assert.ok(alertPlanMatches(revoke,drive,false))
    assert.ok(!alertPlanMatches(revoke,drive,true))
    assert.ok(!alertPlanMatches({...revoke,input:plan.input},drive,false))
  }
  const receipt = {operation_id:id,vault_id:drive,model_id:null}
  assert.ok(alertReceiptMatches(receipt,plan))
  for (const patch of [{vault_id:id},{operation_id:drive},{model_id:drive},{observations:[]}])
    assert.ok(!alertReceiptMatches({...receipt,...patch},plan))
})

test('existing client edits bind one registered vault, explicit transition and exact scoped receipt', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const planId = drive.replace('1234','abcd')
  for (const [client,destination] of [['codex','CODEX_HOME/config.toml'],
    ['claude-code','HOME/.claude.json'],['claude-code','CLAUDE_CONFIG_DIR/.claude.json']]) {
    for (const [change,before,after,phrase] of [
      ['enable',false,true,'ENABLE '+client+' INVENTORY'],
      ['disable',true,false,'DISABLE '+client+' INVENTORY'],
      ['disconnect',true,null,'DISCONNECT '+client],
      ['disconnect',false,null,'DISCONNECT '+client],
    ]) {
      const fields = {drive,client,change}
      const plan = {plan_id:planId,vault_id:drive,client,change,inventory_before:before,
        inventory_after:after,destination,created_at:1700000000,expires_at:1700001800,plan_hash:'a'.repeat(64)}
      assert.equal(clientChangePhrase(client,change),phrase)
      assert.ok(clientChangeMatches(plan,fields))
      assert.ok(!clientInstallMatches(plan,{drive,client,inventory:'false'}))
      for (const key of Object.keys(plan)) {
        const partial = {...plan}
        delete partial[key]
        assert.ok(!clientChangeMatches(partial,fields),key)
      }
      for (const patch of [{vault_id:planId},{plan_id:drive},{plan_hash:'x'}, {created_at:1699999999},
        {change:'update'},{client:'claude'},{inventory_before:null},{inventory_before:String(before)},
        {inventory_after:before},{inventory_after:String(after)},{expires_at:1700001801},
        {destination:client==='codex'?'HOME/.claude.json':'CODEX_HOME/config.toml'},
        {destination:'/private/profile'},{settings:'private'},{execution:false}])
        assert.ok(!clientChangeMatches({...plan,...patch},fields))
      if (change !== 'disconnect') assert.ok(!clientChangeMatches({...plan,inventory_before:after},fields))
      const receipt = {operation_id:planId,vault_id:drive,client,change,inventory:after}
      assert.ok(clientChangeReceipt(receipt,plan))
      for (const patch of [{operation_id:drive},{vault_id:planId},{client:'wrong'},{change:'wrong'},
        {inventory:before},{inventory:String(after)},{model_id:null},{internal:'private'}])
        assert.ok(!clientChangeReceipt({...receipt,...patch},plan))
    }
  }
  for (const client of ['','other','claude','codex INVENTORY']) assert.equal(clientChangePhrase(client,'enable'),null)
  for (const change of ['','install','remove','enable ',null]) assert.equal(clientChangePhrase('codex',change),null)
})

test('client setup binds one client, user profile, look-only arguments and explicit inventory permission', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const planId = drive.replace('1234','abcd')
  const base = {version:1,plan_id:planId,created_at:1700000000,expires_at:1700001800,caller:'desktop',
    private_context:'a'.repeat(64),vault_id:drive,device:1,directory:2,baseline:'b'.repeat(64),
    effect:'change',offline:true,network:false,execution:false,disclosure:true,trust_change:true,
    permanent:false,download_bytes:0,copy_bytes:0,peak_bytes:256,free_bytes:2**32,files:[],plan_hash:'0'.repeat(64)}
  for (const [client, program, version, destination] of [
    ['codex','codex','0.138.0','CODEX_HOME/config.toml'],
    ['claude-code','claude','2.1.358','CLAUDE_CONFIG_DIR/.claude.json'],
    ['claude-code','claude','2.1.358','HOME/.claude.json'],
  ]) for (const enabled of [false,true]) {
    const fields = {drive,client,inventory:String(enabled)}
    const prefix = program === 'claude' ? ['--scope','user','--transport','stdio'] : []
    const args = ['mcp','add',...prefix,'reliquary','--','<program>','mcp','--vault','<vault>','--level','look']
    if (enabled) args.push('--allow-inventory')
    const registration = {adapter_version:1,client:program,tested_version:version,arguments:args,
      client_scope:'user',inventory:enabled,installed:false,execution:false}
    const input = {action:'install_client',registration}
    const plan = {...base,input,destination}
    const valid = patch => clientInstallMatches({...plan,...patch},fields)
    assert.ok(valid({}))
    assert.equal(clientInstallPhrase(client,fields.inventory),'INSTALL '+client+(enabled?' INVENTORY':''))
    assert.ok(!clientInstallMatches(plan,{...fields,inventory:String(!enabled)}))
    for (const prop of Object.keys(plan)) {
      const partial = {...plan}
      delete partial[prop]
      assert.ok(!clientInstallMatches(partial,fields),prop)
    }
    for (const patch of [{vault_id:planId},{plan_id:drive},{effect:'costly'},{caller:'cli'},
      {offline:false},{network:true},{execution:true},{trust_change:false},{disclosure:false},{permanent:true},
      {files:[{}]},{download_bytes:1},{copy_bytes:1},{peak_bytes:0},{peak_bytes:2**20+1},{free_bytes:42},
      {destination:'/private/config.toml'},{destination:program==='claude'?'CODEX_HOME/config.toml':'HOME/.claude.json'},
      {input:{...input,action:'other'}},{expires_at:1700001801},{plan_hash:'0'},{remote:null}]) assert.ok(!valid(patch))
    for (const patch of [{client:'other'},{tested_version:'latest'},{adapter_version:2},{client_scope:'project'},
      {execution:true},{installed:true},{inventory:!enabled},{env:{}},{arguments:[...args,'--allow-inventory']},
      {arguments:args.map(x=>x==='look'?'save':x)},{arguments:args.map(x=>x==='<vault>'?'/private':x)}])
      assert.ok(!valid({input:{...input,registration:{...registration,...patch}}}))
    const receipt = {operation_id:planId,vault_id:drive,model_id:null}
    assert.ok(clientInstallReceipt(receipt,plan))
    for (const patch of [{operation_id:drive},{vault_id:planId},{model_id:planId},{settings:'private'}])
      assert.ok(!clientInstallReceipt({...receipt,...patch},plan))
  }
  for (const client of ['',null,'claude','codex INVENTORY']) assert.equal(clientInstallPhrase(client,'false'),null)
  for (const permission of [true,false,null,'1','']) assert.equal(clientInstallPhrase('codex',permission),null)
})

test('transfer allowance binds one UTC day and accounts for shared reservations even above the limit', () => {
  const day = '2028-02-29'
  const limit = 50_000_000_000
  const base = {utc_day:day,limit_bytes:limit,charged_bytes:0,reserved_bytes:0,remaining_bytes:limit}
  const matches = changes => transferUsageMatches({...base,...changes},day)
  assert.ok(matches({}))
  assert.ok(matches({charged_bytes:100,reserved_bytes:200,remaining_bytes:limit-300}))
  assert.ok(matches({charged_bytes:limit,remaining_bytes:0}))
  assert.ok(matches({reserved_bytes:limit+1,remaining_bytes:0}))
  assert.ok(matches({charged_bytes:limit+1,reserved_bytes:3,remaining_bytes:0}))
  for (const change of [{utc_day:'2028-02-28'},{limit_bytes:limit+1},{remaining_bytes:limit-1},
    {reserved_bytes:1},{charged_bytes:1},{plan_id:'private'},{charged_bytes:limit,remaining_bytes:-1},
    {charged_bytes:Number.MAX_SAFE_INTEGER,reserved_bytes:1,remaining_bytes:0}])
    assert.ok(!matches(change))
  for (const key of Object.keys(base)) {
    const partial = {...base}
    delete partial[key]
    assert.ok(!transferUsageMatches(partial,day))
    for (const n of [null,'0',true,{},-1,0.5,Infinity,NaN,Number.MAX_SAFE_INTEGER+1])
      assert.ok(!matches({[key]:n}))
  }
  for (const bad of ['2027-02-29','2028-02-30','2028-2-29','2028-13-01','2028-02-29T00:00:00Z'])
    assert.ok(!transferUsageMatches({...base,utc_day:bad},bad))
  assert.ok(!transferUsageMatches(null,day))
})

test('pending approvals expose only bounded read-only summaries with exact scoped effects', () => {
  const page = {approvals:[],unavailable:0,next_offset:null}
  assert.ok(approvalPageMatches(page,0))
  // Already approved or expired requests may occupy an entire scanned page.
  assert.ok(approvalPageMatches({...page,next_offset:64},32))
  const item = (n, action = 'add', effect = 'costly', network = false) => ({
    plan_id:'0193a000-1111-7000-8000-' + String(n).padStart(12,'0'),
    action,effect,network,expires_at:1800000000,
  })
  const approvals = [item(5), item(4,'copy'), item(3,'save','costly',true), item(2,'check','change'),
    item(1,'remove','change'), item(0,'remove.now','permanent')]
  const mixed = {approvals,unavailable:26,next_offset:32}
  assert.ok(approvalPageMatches(mixed,0))
  assert.ok(approvalPageMatches({...page,approvals:Array.from({length:32},(_,i)=>item(i))},64))
  for (const offset of [-32,1,'0',NaN,Number.MAX_SAFE_INTEGER]) assert.ok(!approvalPageMatches(page,offset))
  for (const change of [{unavailable:27},{unavailable:-1},{unavailable:'0'},{next_offset:0},{next_offset:33},
    {next_offset:'32'},{command:'unexpected'},{approvals:null},{approvals:[item(1),item(1)]}])
    assert.ok(!approvalPageMatches({...mixed,...change},0))
  for (const change of [{plan_id:item(1).plan_id+' --yes'},{plan_id:'../private'},
    {action:'__proto__'},{action:'install'},{action:'remove.now'},{effect:'permanent'},{network:true},
    {action:'save',network:false},{caller:'private'},{command:'rlq approve'},{expires_at:'1800000000'},
    {expires_at:0},{expires_at:8640000000001}])
    assert.ok(!approvalPageMatches({...page,approvals:[{...item(0),...change}]},0))
})

test('historical estimates require a live matching save and only disclose counts, sizes and time', () => {
  const now = 1800000000000
  const item = {plan_id:evidenceVault, action:'save', effect:'costly', network:true, expires_at:1800000010}
  const estimate = {created_at:1799999500,files:3,missing_count:2,download_bytes:12345,
    peak_bytes:200000,recovery_bytes:654,index_bytes:256}
  const result = {summary:{...item},estimate}
  assert.ok(approvalEstimateMatches(result,item,now))
  assert.ok(approvalEstimateMatches({...result,estimate:{...estimate,download_bytes:0,missing_count:0}},item,now))
  assert.ok(!approvalEstimateMatches(result,item,item.expires_at * 1000))
  for (const bad of [null,{},[],{...result,repo:'private'},{...result,binding:evidenceDigest},
    {...result,summary:null},{...result,estimate:null}])
    assert.ok(!approvalEstimateMatches(bad,item,now))
  for (const change of [{plan_id:'0193a000-1111-7000-8000-000000000005'},
    {expires_at:item.expires_at + 1},{effect:'permanent'},{network:false},{caller:'private'}])
    assert.ok(!approvalEstimateMatches({...result,summary:{...item,...change}},item,now))
  for (const change of [{action:'copy',network:false},{action:'add',network:false},{network:false},
    {plan_id:'invalid'},{effect:'change'},{extra:'private'}]) {
    const summary = {...item,...change}
    assert.ok(!approvalEstimateMatches({...result,summary},summary,now))
  }
  const valid = value => approvalEstimateMatches({...result,estimate:value},item,now)
  for (const change of [{files:0},{created_at:0},{created_at:now/1000+1},{path:'private'},
    {approval:true},{revision:'private'},{network:true}]) assert.ok(!valid({...estimate,...change}))
  for (const key of Object.keys(estimate)) {
    const subset = {...estimate}
    delete subset[key]
    assert.ok(!valid(subset))
    for (const bad of [null,'1',false,-1,1.5,NaN,Number.MAX_SAFE_INTEGER+1])
      assert.ok(!valid({...estimate,[key]:bad}))
  }
})

test('declining requires the exact live pending row, worker binding and typed plan ID', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234', binding = 'b'.repeat(64)
  const expiry = 1800000000, now = expiry * 1000 - 1
  for (const [action,effect] of [['save','costly'],['remove','change'],['remove.now','permanent']]) {
    const item = {plan_id:id,action,effect,network:action==='save',expires_at:expiry}
    const review = {summary:{...item},binding}
    assert.ok(declineReviewMatches(review,item,now))
    assert.deepEqual(declineFields(review,item,id,now),{id,binding,typed:id})
    for (const typed of ['',id.toUpperCase(),id+' ',id+'\n',binding,'REJECT '+id])
      assert.equal(declineFields(review,item,typed,now),null)
    for (const change of [{binding:'B'.repeat(64)},{binding:'a'.repeat(63)},{binding:null},
      {summary:null},{command:'rlq approve'},{hash:binding}])
      assert.equal(declineFields({...review,...change},item,id,now),null)
    for (const change of [{plan_id:id.replace('1234','abcd')},{action:'add',effect:'costly',network:false},
      {network:!item.network},{expires_at:expiry+1},{private:true}])
      assert.ok(!declineReviewMatches({...review,summary:{...item,...change}},item,now))
    for (const invalid of [{action:'unknown'},{plan_id:'fake'},{network:!item.network}]) {
      const summary = {...item,...invalid}
      assert.ok(!declineReviewMatches({binding,summary},summary,now))
    }
    assert.equal(declineFields(review,item,id,now+1),null)
    assert.equal(declineFields(review,item,id,now+1000),null)
  }
})

test('confirming identity binds one unconfirmed copy, independent evidence and only a local trust change', () => {
  const id = i => '0193a000-1111-7000-8000-1111ccdd123' + i
  const drive = {id:id(1),path:'/tmp/vault'}
  const model = {id:id(2),confirmed:false,content_id:'c'.repeat(64)}
  const expected = 'd'.repeat(64), folder = '/tmp/proof'
  const input = {action:'adopt',initialize:false,model:model.id,evidence:folder,identity_sha256:expected}
  const adoption = {source_vault:drive.path,content_id:model.content_id,fingerprint:'e'.repeat(64),record:'f'.repeat(64)}
  const plan = {version:1,plan_id:id(3),created_at:1700000000,expires_at:1700001800,caller:'desktop',
    private_context:'a'.repeat(64),input,destination:'RELIQUARY_HOME',vault_id:drive.id,device:1,directory:2,
    baseline:'b'.repeat(64),effect:'change',offline:true,network:false,execution:false,disclosure:false,
    trust_change:true,permanent:false,download_bytes:0,copy_bytes:0,peak_bytes:65536,free_bytes:2**32,
    files:[],plan_hash:'0'.repeat(64),adoption}
  const check = p => adoptionMatches(p,drive,model,folder,expected)
  assert.equal(check(plan),true)
  for (const key of Object.keys(plan)) {
    const partial = {...plan}
    delete partial[key]
    assert.equal(check(partial),false,key)
  }
  for (const change of [{caller:'cli'},{version:2},{vault_id:id(4)},{destination:drive.path},
    {plan_id:model.id},{effect:'costly'},{offline:false},{network:true},{execution:true},{disclosure:true},
    {trust_change:false},{permanent:true},{files:[{}]},{free_bytes:65536},{peak_bytes:0},{copy_bytes:1},
    {download_bytes:1},{deletions:[]},{expires_at:plan.expires_at+1},{plan_hash:'invalid'}])
    assert.equal(check({...plan,...change}),false)
  for (const change of [{model:id(4)},{initialize:true},{evidence:'/tmp/elsewhere'},
    {identity_sha256:model.content_id},{action:'backup'},{extra:true}])
    assert.equal(check({...plan,input:{...input,...change}}),false)
  for (const change of [{content_id:expected},{source_vault:folder},{fingerprint:null},{record:''},{extra:true}])
    assert.equal(check({...plan,adoption:{...adoption,...change}}),false)
  for (const evidence of [drive.path,drive.path+'/export','/tmp','relative','/tmp/proof/../other'])
    assert.equal(adoptionMatches({...plan,input:{...input,evidence}},drive,model,evidence,expected),false)
  assert.equal(adoptionMatches(plan,drive,{...model,confirmed:true},folder,expected),false)
  const receipt = {operation_id:plan.plan_id,vault_id:drive.id,model_id:model.id}
  assert.equal(adoptionReceiptMatches(receipt,plan),true)
  for (const change of [{operation_id:id(9)},{model_id:id(4)},{vault_id:id(5)},{model_ids:[id(2)]}])
    assert.equal(adoptionReceiptMatches({...receipt,...change},plan),false)
})

test('backup verification binds the ordered vaults, source states and exact single-model request', () => {
  const id = i => '0193a000-1111-7000-8000-1111ccdd123' + i
  const model = id(9)
  const targets = [id(1),id(2)]
  const peer = (vault, backup) => ({
    backup_vault:vault, same_volume:false, shared_backing_detected:false, independence_confirmed:false,
    backup_checks:[{model_id:model, source:'verified', backup}],
  })
  const a = {...peer(targets[0],'verified'), independence_confirmed:true}
  const b = peer(targets[1],'offline')
  const count = {content_id:'a'.repeat(64), model_ids:[model], verified_vaults:2, independent_copies:2,
    at_risk:false, copy_goal:3, goal_shortfall:1}
  const single = {...a, source_vault:id(0), copy_counts:[count]}
  const report = {...single, additional_backups:[b]}
  assert.deepEqual(backupSummary(report,targets,model), {peers:[a,b],counts:[count]})
  assert.deepEqual(backupSummary(single,[targets[0]],model), {peers:[a],counts:[count]})
  const eight = [...targets,...Array.from({length:6},(_,i)=>id(i+3))]
  assert.equal(backupSummary({...single,additional_backups:eight.slice(1).map(t=>peer(t,'missing'))},eight,null).peers.length,8)
  for (const ids of [null,[],[id(1)],[...targets].reverse(),[id(1),id(1)],[id(0),id(1)], [...eight,id(9)]])
    assert.equal(backupSummary(report,ids,model),null)
  for (const bad of [id(8),undefined,model.toUpperCase(),'name'])
    assert.equal(backupSummary(report,targets,bad),null)
  for (const change of [{source_vault:id(1)}, {source_vault:'drive'}, {additional_backups:null},
    {additional_backups:[]}, {additional_backups:[b,b]}, {additional_backups:[null]},
    {same_volume:true}, {shared_backing_detected:true}, {independence_confirmed:false},
    {backup_vault:id(3)}, {backup_checks:[]}, {backup_checks:[null]}, {copy_counts:[]}, {copy_counts:[null]},
    {copy_counts:[count,count]}, {path:'private'}, {backup_checks:[...a.backup_checks,...a.backup_checks]}])
    assert.equal(backupSummary({...report,...change},targets,model),null)
  for (const change of [{same_volume:null}, {independence_confirmed:true}, {shared_backing_detected:true},
    {backup_checks:[]},{backup_vault:targets[0]}, {extra:true}])
    assert.equal(backupSummary({...report,additional_backups:[{...b,...change}]},targets,model), null)
  for (const change of [{model_id:id(8)}, {source:'damaged'}, {source:'offline'}, {backup:'invalid'}, {other:true}]) {
    const bad = {...b,backup_checks:[{...b.backup_checks[0],...change}]}
    assert.equal(backupSummary({...report,additional_backups:[bad]},targets,null),null)
  }
  for (const change of [{model_ids:[]},{model_ids:[model,model]}, {model_ids:[id(8)]}, {content_id:'A'.repeat(64)},
    {verified_vaults:3}, {independent_copies:3}, {independent_copies:1,at_risk:true,goal_shortfall:2},
    {at_risk:true}, {goal_shortfall:0}, {copy_goal:0}, {copy_goal:2.5}, {copy_goal:null},
    {copy_goal:2**32,goal_shortfall:2**32-2}, {independent_copies:'2'}, {details:'leak'}])
    assert.equal(backupSummary({...report,copy_counts:[{...count,...change}]},targets,model),null)
})

test('whole-vault backup coverage groups copies and bounds independence without assuming peer separation', () => {
  const id = i => '0193a000-1111-7000-8000-1111ccdd123' + i
  const targets = [id(1),id(2)]
  const peer = vault => ({
    backup_vault:vault, same_volume:false, shared_backing_detected:false, independence_confirmed:true,
    backup_checks:[
      {model_id:id(4),source:'damaged',backup:'verified'},
      {model_id:id(5),source:'unconfirmed',backup:'missing'},
      {model_id:id(3),source:'verified',backup:vault === id(1) ? 'unavailable' : 'verified'},
    ],
  })
  const counts = [
    {model_ids:[id(4),id(3)],content_id:'a'.repeat(64),verified_vaults:3,independent_copies:2,
      at_risk:false,copy_goal:1,goal_shortfall:0},
    {model_ids:[id(5)],content_id:'b'.repeat(64),verified_vaults:0,independent_copies:0,
      at_risk:true,copy_goal:null,goal_shortfall:null},
  ]
  const report = {source_vault:id(0), ...peer(id(1)), additional_backups:[peer(id(2))], copy_counts:counts}
  const parse = r => backupSummary(r,targets,null)
  assert.deepEqual(parse(report),{peers:targets.map(peer),counts})
  assert.equal(backupSummary(report,targets,id(4)),null)
  for (const change of [
    r => r.copy_counts.pop(),
    r => r.copy_counts.reverse(),
    r => r.copy_counts[0].model_ids.reverse(),
    r => r.copy_counts[0].model_ids.push(id(5)),
    r => r.additional_backups[0].backup_checks.reverse(),
    r => r.additional_backups[0].backup_checks.pop(),
    r => { r.additional_backups[0].backup_checks[1].backup='offline' },
    r => { r.copy_counts[1].verified_vaults=1 },
    r => { r.copy_counts[1].independent_copies=1 },
    r => { r.copy_counts[0].verified_vaults=4 },
  ]) {
    const wrong = structuredClone(report)
    change(wrong)
    assert.equal(parse(wrong),null)
  }
  const shared = structuredClone(report)
  for (const p of [shared,...shared.additional_backups])
    Object.assign(p, {same_volume:true,shared_backing_detected:true,independence_confirmed:false})
  assert.equal(parse(shared),null)
  Object.assign(shared.copy_counts[0], {independent_copies:1,at_risk:true})
  assert.ok(parse(shared))
  counts[0].independent_copies = 3
  assert.ok(parse(report))
})

test('a vault check covers every saved copy, grouping problems first without merging IDs', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const models = Array.from({ length: 18 }, (_, i) => ({
    id: '0193a000-1111-7000-8000-' + String(i).padStart(12, '0'),
    content_id: 'a'.repeat(64), name: 'sample', total_bytes: 1024, confirmed: i !== 1,
  }))
  const scope = inspectAllScope(drive, models)
  assert.equal(scope.total, 18 * 1024)
  const checks = models.map(({id, content_id}, i) => ({
    model_id:id, content_id, status: ['verified','unconfirmed','damaged','altered'][i] ?? 'verified',
  }))
  const reply = {vault_id:drive, checks}
  const report = inspectAllResults(scope, reply)
  assert.deepEqual(report.counts, {verified:15, unconfirmed:1, damaged:1, altered:1})
  assert.deepEqual(report.entries.slice(0,3).map(row => row.status), ['altered','damaged','unconfirmed'])
  assert.deepEqual(report.entries.map(row => row.id).sort(), models.map(m => m.id))
  assert.equal(inspectAllResults(scope, {...reply,vault_id:models[0].id}), null)
  for (const invalid of [null, [], checks.slice(1), [...checks,checks[0]], [checks[1],...checks.slice(1)]])
    assert.equal(inspectAllResults(scope, {vault_id:drive, checks:invalid}), null)
  for (const change of [{model_id:drive}, {content_id:'b'.repeat(64)}, {status:'ready'},
      {status:'__proto__'}, {status:'unconfirmed'}, {history:true}])
    assert.equal(inspectAllResults(scope, {...reply,checks:[{...checks[0],...change},...checks.slice(1)]}), null)
  assert.equal(inspectAllResults(scope, {...reply, checks:checks.map(c => ({...c,status:'verified'}))}), null)
  for (const invalid of [[], [...models, models[0]], [{...models[0], total_bytes:-1}],
      [{...models[0], total_bytes:Number.MAX_SAFE_INTEGER}, models[1]], [{...models[0],id:'short'}]])
    assert.equal(inspectAllScope(drive, invalid), null)
  assert.ok(inspectAllCurrent(scope, {id:drive, models:[...models].reverse()}))
  assert.ok(!inspectAllCurrent(scope, {id:models[0].id, models}))
  assert.ok(!inspectAllCurrent(scope, {id:drive, models:[models[1], ...models.slice(1)]}))
  models[0].content_id = 'b'.repeat(64)
  assert.ok(!inspectAllCurrent(scope, {id:drive, models}))
  assert.equal(inspectAllResults(inspectAllScope(drive, models), reply), null)
  assert.deepEqual(inspectAllResults(scope, reply), report)
})

test('the runtime offer uses only the reviewed save drive and a full, ordered pack receipt', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const d = {id,path:'/target',free:10000000,trashed:false,purging:false}
  const active = {...d,id:id.replace('1234','4444'),path:'/active'}
  const file = {path:'m.bin',size:10,sha256:'3'.repeat(64)}
  const models = ['org/a','org/b'].map(repo => ({repo,variant:'archive',source:'huggingface',
    revision:'a'.repeat(40),files:[file]}))
  const ids = ['aaaa','bbbb'].map(suffix => id.replace('1234',suffix))
  const items = models.map(({repo,revision,variant}) => ({revision,variant,bytes:10,
    source_url:'https://huggingface.co/'+repo+'/tree/'+revision, missing:[],licence_review:{summary:'ok'},
    selected:[{path:file.path,size:file.size,algorithm:'sha256',hash:file.sha256}]}))
  items[0].reuse = {model_id:ids[0]}
  const p = {version:1,plan_id:id.replace('1234','cccc'),plan_hash:'1'.repeat(64),caller:'desktop',
    effect:'costly',destination:d.path,vault_id:id,input:{action:'pack_save',pack:{models}},
    network:true,offline:false,execution:false,disclosure:false,trust_change:false,permanent:false,
    pack_items:items,copy_bytes:10,download_bytes:10}
  const out = {operation_id:p.plan_id,vault_id:id,model_id:null,model_ids:ids,reused_bytes:10}
  assert.ok(savedRuntimeDrive(d,[active,d],p,out))
  assert.ok(!savedRuntimeDrive(active,[active,d],p,out))
  assert.ok(!savedRuntimeDrive(d,[active],p,out))
  assert.ok(!savedRuntimeDrive(d,[d,{...d}],p,out))
  for (const patch of [{path:'/moved'},{id:active.id},{free:null},{trashed:true},{purging:true}]) {
    const changed = {...d,...patch}
    assert.ok(!savedRuntimeDrive(changed,[changed],p,out))
  }
  assert.ok(packReviewMatches(p,d,models))
  assert.ok(packReceiptMatches(out,p,d,models))
  for (const change of [{destination:active.path},{vault_id:active.id},{plan_hash:null},{execution:true},
    {pack_items:items.slice(1)},{pack_items:[...items].reverse()},{copy_bytes:20},{network:false}])
    assert.ok(!packReviewMatches({...p,...change},d,models))
  for (const change of [{model_ids:[ids[1]]},{model_ids:[...ids].reverse()},{model_ids:[ids[0],ids[0]]},
    {operation_id:active.id},{vault_id:active.id},{model_id:ids[0]},{reused_bytes:9},{reused_bytes:21}])
    assert.ok(!packReceiptMatches({...out,...change},p,d,models))
  const single = {...p,remote:items[0],input:{action:'hub',repo:models[0].repo,revision:models[0].revision,
    variant:'archive',expected:[file]},copy_bytes:0,download_bytes:0}
  delete single.pack_items
  const receipt = {operation_id:out.operation_id,vault_id:id,model_id:ids[0],reused_bytes:10}
  assert.ok(packReceiptMatches(receipt,single,d,[models[0]]))
  assert.ok(!packReceiptMatches(receipt,single,d,[models[1]]))
  assert.ok(!packReceiptMatches({...receipt,model_id:ids[1]},single,d,[models[0]]))
  assert.ok(!packReceiptMatches(receipt,single,d,[{...models[0],files:[{...file,sha256:'f'.repeat(64)}]}]))
})

test('single-model receipts bind the reviewed operation and drive, including resumes and existing seals', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const operation = '0193a000-2222-7000-9000-2222ccddabcd'
  const saved = '0193a000-0001-7000-b000-3333ccdd9876'
  const out = {operation_id:operation,vault_id:drive,model_id:saved}
  const local = {version:1,caller:'desktop',effect:'costly',plan_id:operation,plan_hash:'a'.repeat(64),
    vault_id:drive,network:false,offline:true,disclosure:false,execution:false,trust_change:false,
    permanent:false,input:{action:'add',kind:'folder',item:null}}
  for (const kind of ['folder','folder-chat','lmstudio','hf_cache','ollama']) {
    const item = ['ollama','hf_cache'].includes(kind) ? 'sample' : null
    assert.ok(savedReceiptMatches(out,{...local,input:{action:'add',kind,item}},drive))
  }
  const online = {...local,network:true,offline:false}
  const web = {...online,input:{action:'web'},web_retry_bytes:800}
  assert.ok(savedReceiptMatches(out,web,drive))
  assert.ok(savedReceiptMatches({...out,reused_bytes:120},web,drive))
  assert.ok(!savedReceiptMatches({...out,reused_bytes:801},web,drive))
  const hub = {...online,input:{action:'hub'},remote:{bytes:800}}
  const resumed = {...out,reused_bytes:120}
  assert.ok(savedReceiptMatches(resumed,hub,drive))
  assert.ok(!savedReceiptMatches(out,hub,drive))
  assert.ok(!savedReceiptMatches({...out,reused_bytes:801},hub,drive))
  const pinned = {...hub,input:{action:'hub',expected:[{path:'sample.gguf'}]},
    remote:{bytes:800,reuse:{model_id:saved}}}
  assert.ok(savedReceiptMatches({...out,reused_bytes:800},pinned,drive))
  assert.ok(!savedReceiptMatches({...out,reused_bytes:800,model_id:operation},pinned,drive))
  assert.ok(!savedReceiptMatches(out,local,saved))
  for (const change of [{operation_id:saved},{vault_id:saved},{model_id:saved.toUpperCase()},
    {model_id:null},{model_id:'sample'},{model_id:saved.replace('-7000','-4000')},
    {model_ids:[saved]},{reused_bytes:-1},{ollama_tag:'other'}])
    assert.ok(!savedReceiptMatches({...out,...change},local,drive))
  for (const change of [{caller:'cli'},{plan_hash:'bad'},{network:true},{offline:false},{disclosure:true},
    {execution:true},{trust_change:true},{permanent:true},{deletions:[]},{pack_items:[{}]},
    {input:{action:'pack_save'}},{input:{action:'add',kind:'unknown'}},{input:{action:'remove'}}])
    assert.ok(!savedReceiptMatches(out,{...local,...change},drive))
  assert.ok(!savedReceiptMatches(resumed,{...hub,input:{action:'hub',use_hf_token:true}},drive))
  assert.ok(!savedReceiptMatches(out,{...web,input:{action:'web',alternative:{}}},drive))
  assert.ok(!savedReceiptMatches(null,null,null))
})

test('single GGUF receipts open only their confirmed ready copy on the fresh destination', () => {
  const drive={id:evidenceVault,path:'/vault',free:1024,trashed:false,purging:false}
  const id=evidencePin.model, other=id.replace('5678','9999'), content_id=evidenceDigest
  const revision='1'.repeat(40), repo='test/sample', name='sample'
  const weight={path:'q4.gguf',role:'weights',algorithm:'sha256',hash:'a'.repeat(64),size:900}
  const card={path:'README.md',role:'card',algorithm:'git-blob-sha1',hash:'b'.repeat(40),size:100}
  const remote={revision,source_url:'https://huggingface.co/'+repo+'/tree/'+revision,
    variant:'gguf',selected:[weight,card],bytes:1000,missing:['template'],licence_review:{summary:'ok'}}
  const plan={version:1,caller:'desktop',effect:'costly',vault_id:drive.id,destination:drive.path,
    plan_id:id.replace('5678','abcd'),plan_hash:'f'.repeat(64),network:true,offline:false,
    disclosure:false,execution:false,trust_change:false,permanent:false,copy_bytes:1000,download_bytes:1000,
    input:{action:'hub',name,repo,revision,variant:weight.path},remote}
  const out={vault_id:drive.id,model_id:id,operation_id:plan.plan_id,reused_bytes:240}
  const eligible=(p=plan,r=out)=>savedProviderEligible(drive,[drive],p,r)
  assert.ok(eligible())
  assert.ok(!eligible({...plan,remote:undefined}))
  for(const change of [{variant:'archive'},{variant:'original'},{bytes:900},
    {selected:[card]},{selected:[weight,{...card,role:'weights'}]},
    {selected:[{...weight,path:'weights.safetensors'},card]},{revision:'2'.repeat(40)}])
    assert.ok(!eligible({...plan,remote:{...remote,...change}}))
  assert.ok(!eligible({...plan,input:{...plan.input,variant:'archive'}}))
  for(const role of ['projector','helper','adapter','base','ambiguous','unknown'])
    assert.ok(!eligible({...plan,remote:{...remote,selected:[weight,{...card,role}]}}))
  assert.ok(!eligible(plan,{...out,model_ids:[id,other]}))
  assert.ok(!eligible(plan,{...out,operation_id:other}))
  const files=remote.selected.map(f=>({path:f.path,size:f.size,sha256:f.algorithm==='sha256'?f.hash:content_id}))
  const pack={...plan,input:{...plan.input,expected:files,variant:'gguf'},copy_bytes:0,download_bytes:0,
    remote:{...remote,reuse:{model_id:id}}}
  const reused={...out,reused_bytes:1000}
  assert.ok(packReceiptMatches(reused,pack,drive,[{source:'huggingface',repo,variant:'gguf',revision,files}]))
  assert.ok(eligible(pack,reused))
  assert.ok(!eligible(pack,{...reused,model_id:other}))
  const copy={id,name:'custom',originalName:name,location:'sample/111111111111-gguf',content_id,
    total_bytes:1000,confirmed:true}
  const older={...copy,id:other,location:'sample/older'}
  const group={current_vault:drive.id,content_id,current_models:[
    {model_id:other,status:'changed'},{model_id:id,status:'never_checked'}]}
  const ready={purpose:'ready',incomplete_chat:false,files:2,matched:2}
  const library={id:drive.id,models:[older,copy],groups:[group],evidence:{[id]:ready,[other]:ready}}
  function state(l=library,d=drive,p=plan,r=out){
    return savedProviderState(d,[d],p,r,l,savedModel(inventory(l),id))
  }
  assert.equal(state(),'check')
  assert.equal(state(library,drive,pack,reused),'check')
  assert.equal(state({...library,models:[older]}),null)
  assert.equal(state({...library,models:[older,copy,copy]}),null)
  assert.equal(state({...library,id:other}),null)
  for(const change of [{path:'/elsewhere'},{free:null},{trashed:true}])
    assert.equal(state(library,{...drive,...change}),null)
  for(const change of [{confirmed:false},{originalName:'another'},{content_id:'wrong'},
    {total_bytes:900},{location:older.location}])
    assert.equal(state({...library,models:[older,{...copy,...change}]}),null)
  for(const change of [{purpose:'archive'},{incomplete_chat:true}])
    assert.equal(state({...library,evidence:{[id]:{...ready,...change}}}),'inspect')
  for(const facts of [null,{...ready,files:3},{...ready,matched:1},{...ready,incomplete_chat:null}])
    assert.equal(state({...library,evidence:{[id]:facts}}),null)
  assert.equal(state({...library,groups:[{...group,current_models:[{model_id:id,status:'changed'}]}]}),'inspect')
})

test('pack actions bind a reused row and a newly downloaded duplicate to separate copies', () => {
  const d = {id:evidenceVault,path:'/vault',free:1024,trashed:false,purging:false}
  const first = evidencePin.model, second = first.replace('5678','9999')
  const file = {path:'sample.gguf',size:20,sha256:'a'.repeat(64)}
  const models = ['1','2'].map(n => ({source:'huggingface',repo:'org/Sample-GGUF',
    revision:n.repeat(40),variant:'gguf',files:[file]}))
  const items = models.map(({repo,revision,variant}) => ({revision,variant,bytes:20,
    source_url:'https://huggingface.co/'+repo+'/tree/'+revision,missing:[],licence_review:{summary:'ok'},
    selected:[{path:file.path,size:20,algorithm:'sha256',hash:file.sha256,role:'weights'}]}))
  items[0].reuse = {model_id:first}
  const p = {version:1,plan_id:first.replace('5678','aaaa'),plan_hash:'1'.repeat(64),caller:'desktop',
    effect:'costly',destination:d.path,vault_id:d.id,input:{action:'pack_save',pack:{models}},
    network:true,offline:false,execution:false,disclosure:false,trust_change:false,permanent:false,
    pack_items:items,copy_bytes:20,download_bytes:20}
  const out = {operation_id:p.plan_id,vault_id:d.id,model_id:null,model_ids:[first,second],reused_bytes:25}
  const copies = out.model_ids.map((id,i) => ({id,name:'display',originalName:'sample',
    location:'sample/'+models[i].revision.slice(0,12)+'-gguf',content_id:evidenceDigest,
    confirmed:true,total_bytes:20}))
  const group = {current_vault:d.id,content_id:evidenceDigest,current_models:[
    {model_id:first,status:'changed',incomplete_scan:true},{model_id:second,status:'never_checked'}]}
  const ready = {purpose:'ready',incomplete_chat:false,files:1,matched:1}
  const library = {id:d.id,models:copies,groups:[group],evidence:{[first]:ready,[second]:ready}}
  function state(i, l=library, r=out, drive=d, id=out.model_ids[i]) {
    return savedPackState(drive,[drive],p,r,models,i,l,savedModel(inventory(l),id))
  }
  assert.ok(savedProviderWeight(models[1],items[1]))
  assert.equal(state(0),'inspect')
  assert.equal(state(1),'check')
  assert.equal(state(1,{...library,models:[...copies].reverse()}),'check')
  assert.equal(state(1,library,out,d,first),null)
  assert.equal(state(1,library,out,{...d,path:'/different'}),null)
  assert.equal(state(1,library,{...out,model_ids:[second,first]}),null)
  assert.equal(state(1,library,{...out,model_ids:[first,d.id]}),null)
  assert.equal(state(1,{...library,models:[copies[0]]}),null)
  assert.equal(state(1,{...library,models:[...copies,copies[1]]}),null)
  assert.equal(state(1,{...library,evidence:{[first]:ready}}),null)
  assert.equal(state(1,{...library,evidence:{[second]:{...ready,incomplete_chat:true}}}),'inspect')
  const changed = patch => state(1,{...library,models:[copies[0],{...copies[1],...patch}]})
  const base = copies[1].location
  assert.equal(changed({location:base+'-'+evidenceDigest.slice(0,12)}),'check')
  for (const patch of [{location:base+'-other'},{location:'sample/333333333333-gguf'},
    {originalName:'different'},{total_bytes:19},{confirmed:false}]) assert.equal(changed(patch),null)
  items[1].selected[0].role = 'projector'
  assert.ok(!savedProviderWeight(models[1],items[1]))
  assert.equal(state(1),'inspect')
  items[1].selected[0].role = 'weights'
  models[1].variant = items[1].variant = 'archive'
  assert.ok(!savedProviderWeight(models[1],items[1]))
  assert.equal(changed({location:'sample/222222222222-archive'}),'inspect')

  // For two new copies there is no reuse pin to detect swapped IDs. Check
  // the actual repository name even with identical display names and bytes.
  delete items[0].reuse
  p.copy_bytes = p.download_bytes = 40
  models[1].variant = items[1].variant = 'gguf'
  models[1].revision = items[1].revision = models[0].revision
  models[1].repo = 'org/Other-GGUF'
  items[1].source_url = 'https://huggingface.co/org/Other-GGUF/tree/'+models[1].revision
  const fresh = {...library,models:[copies[0],{...copies[1],originalName:'other',location:'other/111111111111-gguf'}]}
  const swapped = {...out,model_ids:[second,first]}
  assert.equal(state(1,fresh),'check')
  assert.ok(packReceiptMatches(swapped,p,d,models))
  assert.equal(state(1,fresh,swapped,d,first),null)
  assert.equal(state(0,fresh,swapped,d,second),null)
})

test('a saved model must still exist exactly once, even when a different copy heads its group', () => {
  const first = '0193a000-1111-7000-8000-1111ccdd1234'
  const id = '0193a000-1111-7000-8000-2222ccdd1234'
  const content_id = 'e'.repeat(64)
  const models = [{id:first,name:id,location:'older',content_id}, {id,name:'other',location:'fresh',content_id}]
  const group = {content_id,at_risk:false,remembered_vaults:['copy'],current_models:[
    {model_id:first,status:'changed',incomplete_scan:true},{model_id:id,status:'recent'},
  ]}
  const rows = inventory({models,groups:[group]})
  const copy = savedModel(rows,id)
  assert.equal(copy.id,id)
  assert.equal(copy.location,'fresh')
  assert.equal(copy.status,'recent')
  assert.ok(!copy.incomplete_scan)
  assert.equal(copy.copies,rows[0].copies)
  assert.deepEqual(copy.remembered_vaults,['copy'])
  assert.equal(copy.at_risk,false)
  assert.equal(rows[0].id,first)
  assert.equal(savedModel(rows,first).id,first)
  for (const wrong of [null,id.toUpperCase(),id.slice(-8),content_id,'other']) assert.equal(savedModel(rows,wrong),null)
  assert.equal(savedModel(inventory({models:models.slice(0,1),groups:[group]}),id),null)
  assert.equal(savedModel([{...rows[0],id,copies:[rows[0].copies[0]]}],id),null)
  assert.equal(savedModel([{...rows[0],current_models:group.current_models.slice(0,1)}],id),null)
  assert.equal(savedModel([...rows,...rows],id),null)
  assert.equal(savedModel(inventory({models:[...models,models[1]],groups:[group]}),id),null)
  assert.equal(savedModel(inventory({models:[...models,{...models[1],content_id:'other'}],groups:[group]}),id),null)
})

test('local imports bind the selected folder, drive and explicit chat choice to an offline review', () => {
  const input = { action: 'add', kind: 'folder-chat', name: 'sample', source: '/picked', item: null }
  const plan = {
    caller: 'desktop', offline: true, permanent: false,
    input, vault_id: 'drive', network: false, execution: false, disclosure: false, trust_change: false,
    files: [{ path: 'weights.gguf' }, { path: 'LICENSE' }],
  }
  const matches = (p, fields = { mode: 'chat' }) => folderSaveMatches(p, fields, '/picked', 'drive')
  assert.ok(matches(plan))
  const archive = { ...plan, input: { ...input, kind: 'folder' } }
  assert.ok(matches(archive, {}))
  assert.ok(!matches(archive))
  assert.ok(!matches(plan, {}))
  for (const mode of [null, '', 'archive', 'CHAT']) assert.ok(!matches(archive, { mode }))
  assert.ok(!matches(plan, { mode: 'chat', name: 'other' }))
  assert.ok(!matches({ ...plan, input: { ...input, source: '/other' } }))
  assert.ok(!matches({ ...plan, vault_id: 'other' }))
  for (const field of ['execution', 'network', 'disclosure', 'trust_change'])
    assert.ok(!matches({ ...plan, [field]: true }))
  for (const change of [{offline:false}, {caller:'cli'}, {permanent:true}, {deletions:[{}]}, {files:[]}])
    assert.ok(!matches({...plan, ...change}))
})

const model = { id: 'a', name: 'Cedar', content_id: 'A', total_bytes: 8 }
const group = {
  at_risk: true,
  content_id: 'A',
  current_models: [{ model_id: 'a', status: 'recent', last_full: '2026-12-27T12:00:00Z' }],
}
test('full checks, same-volume copies and remembered drives never dismiss backup risk', () => {
  for (const extra of [{}, { same_volume_history: ['B'] }, { remembered_vaults: ['B'] }]) {
    const rows = inventory({ models: [model], groups: [{ ...group, ...extra }] })
    assert.equal(rows[0].last_full, group.current_models[0].last_full)
    assert.equal(notice(rows).action, 'backup')
  }
})
test('group copies, preserve identities, handle control text and search 500 models', () => {
  const models = Array.from({ length: 500 }, (_, i) => ({
    ...model,
    id: String(i),
    content_id: String(i),
  }))
  const rows = inventory({ models: [...models, { ...model, content_id: '0' }], groups: [] })
  assert.equal(rows.length, 500)
  assert.equal(search(rows, '99', 'name').length, 1)
  assert.equal(search(rows, '', 'name').length, 500)
  assert.equal(search(rows, 'nothing', 'size').length, 0)
  assert.equal(notice([]), undefined)
  assert.ok(!safe('a\u202eb').includes('\u202e'))
})
test('search selects the requested copy, even with a different primary', () => {
  const rows = inventory({ models: [model, { ...model, id: 'b', name: 'Other' }], groups: [group] })
  assert.equal(search(rows, 'b', 'needs')[0].id, 'b')
  assert.equal(search(rows, 'other', 'needs')[0].id, 'b')
  assert.equal(rows[0].id, 'a')
  assert.equal(notice([{ ...rows[0], status: 'changed' }]).action, 'inspect')
})

test('health and text must match the same physical copy without leaking primary warnings', () => {
  const ids = ['1111','2222','3333'].map(end => evidenceVault.slice(0,-4)+end)
  const content_id = 'a'.repeat(64)
  const models = ids.map((id,i) => ({id,content_id,location:'folder/'+i,total_bytes:32,
    name:['Birch original','Birch clean','Birch older'][i],confirmed:i!==0}))
  const group = {content_id,at_risk:true,remembered_vaults:['backup'],current_models:[
    {model_id:ids[0],status:'unconfirmed',incomplete_scan:true,last_full:null},
    {model_id:ids[1],status:'recent',last_full:10},
    {model_id:ids[2],status:'stale',last_full:1},
  ]}
  const rows = inventory({models,groups:[group]})
  const organizer = {favorites:[content_id],collections:{Work:[content_id]}}
  const find = (term,health) => search(rows,term,'needs',
    {health,backup:'remembered',collection:'Work',favorite:true},organizer)
  for (const term of ['',content_id,'birch','clean',ids[1].toUpperCase()]) {
    const results = find(term,'recent')
    assert.equal(results.length,1)
    const [copy] = results
    assert.deepEqual(copy,savedModel(rows,ids[1]))
    assert.equal(copy.copies,rows[0].copies)
    assert.equal(copy.location,'folder/1')
    assert.equal(copy.confirmed,true)
    assert.ok(!('incomplete_scan' in copy))
    assert.equal(notice(results).action,'backup')
  }
  assert.equal(find('birch','attention')[0].id,ids[0])
  assert.equal(find('birch','overdue')[0].id,ids[2])
  assert.deepEqual(find('clean','attention'),[])
  assert.deepEqual(find(ids[0],'recent'),[])
  assert.deepEqual(find(ids[1],'overdue'),[])
  assert.deepEqual(find('older','recent'),[])
  assert.equal(search(rows,ids[1],'needs')[0].incomplete_scan,undefined)
  assert.equal(search(rows,'clean','needs')[0].incomplete_scan,undefined)
  assert.equal(rows[0].id,ids[0])
  assert.equal(notice(rows).action,'inspect')
})

test('match words in any order and separate a repeated name from its exact ID', () => {
  const rows = inventory({
    models: [
      { ...model, name: 'alpine-vision' },
      { ...model, id: 'b', content_id: 'B', name: 'alpine-chat' },
      { ...model, id: 'c', content_id: 'C', name: 'alpine-chat' },
    ],
    groups: [],
  })
  assert.deepEqual(
    search(rows, '  CHAT alpine ', 'name').map((m) => m.id),
    ['b', 'c'],
  )
  assert.equal(rows.find((m) => m.id === 'c').duplicate, true)
  assert.equal(rows.find((m) => m.id === 'a').duplicate, false)
})

test('artwork stays stable for each content ID with no markup from model data', async () => {
  const { landscape } = await import('../desktop/artwork.mjs')
  const covers = Array.from({ length: 108 }, (_, i) => landscape(i.toString(16).padStart(64, '0')))
  assert.equal(new Set(covers).size, 108)
  assert.equal(covers[0], landscape('0'.repeat(64)))
  assert.ok(!landscape('<script>').includes('<script>'))
})
test('filters intersect with local search and work across drive copies', async () => {
  const { filterModels } = await import('../desktop/library.mjs')
  const items = [
    { ...model, remembered_vaults: ['d'], status: 'recent' },
    { ...model, content_id: 'B', status: 'changed' },
  ]
  const data = { favorites: ['A', 'B'], collections: { Work: ['A'] } }
  assert.equal(
    filterModels(items, { favorite: true, collection: 'Work', backup: 'remembered' }, data).length,
    1,
  )
  assert.equal(filterModels(items, { collection: 'Work', backup: 'single' }, data).length, 0)
  assert.equal(filterModels(items, { health: 'attention' }, data)[0].content_id, 'B')
})

test('exact identifiers cannot pick a lookalike name or a different saved copy', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const second = '0193a000-1111-7000-8000-2222ccdd1234'
  const digest = 'a'.repeat(64)
  const models = [
    { ...model, id, content_id: digest },
    { ...model, id: second, content_id: 'B' },
    { ...model, name: id, id: 'c', content_id: 'C' },
    { ...model, name: digest, id: 'd', content_id: 'D' },
  ]
  const rows = inventory({ models, groups: [] })
  assert.deepEqual(
    search(rows, id.toUpperCase(), 'needs').map((m) => m.id),
    [id],
  )
  assert.deepEqual(
    search(rows, digest, 'needs').map((m) => m.id),
    [id],
  )
  const removed = inventory({ models: models.slice(1), groups: [] })
  assert.deepEqual(search(removed, id, 'needs'), [])
  assert.deepEqual(search(removed, digest, 'needs'), [])
  const duplicates = search(rows, 'cedar', 'name')
  assert.equal(duplicates.length, 2)
  assert.notEqual(duplicates[0].shortId, duplicates[1].shortId)
})

test('source entry separates public searches, repository links and file links', async () => {
  const { sourceIntent } = await import('../desktop/library.mjs')
  assert.deepEqual(sourceIntent(' DeepSeek R1 '), { term: 'DeepSeek-R1' })
  assert.deepEqual(sourceIntent('Qwen/test'), { repo: 'Qwen/test', revision: 'main' })
  assert.deepEqual(sourceIntent('https://huggingface.co/user/repo/tree/v1'), {
    repo: 'user/repo',
    revision: 'v1',
  })
  assert.deepEqual(
    sourceIntent('https://huggingface.co/a/b/resolve/main/model.gguf?download=true'),
    { repo: 'a/b', revision: 'main', file: 'model.gguf' },
  )
  assert.deepEqual(sourceIntent('https://models.example.org/a.gguf'), {
    url: 'https://models.example.org/a.gguf',
  })
  for (const invalid of [
    'hf_' + 'x'.repeat(34),
    'file:///tmp/a',
    'https://a:b@test.com/file',
    'https://test.com/a?key=secret',
    'https://huggingface.co/x',
    '../x',
    '/private/models',
    'http://test.com/a',
    '',
  ]) {
    assert.equal(sourceIntent(invalid), null)
  }
})

test('one option for each GGUF shard set and no separate projectors', async () => {
  const { modelOptions, initialOption } = await import('../desktop/library.mjs')
  const files = [
    { path: 'part-00001-of-00002.gguf', role: 'weights', size: 7 },
    { path: 'part-00002-of-00002.gguf', role: 'weights', size: 2 },
    { path: 'mmproj.gguf', role: 'projector', size: 3 },
    { path: 'a.safetensors', role: 'weights', size: 12 },
  ]
  const options = modelOptions(files)
  assert.equal(initialOption(options, 'part-00002-of-00002.gguf'), options[0])
  assert.equal(initialOption(options, 'a.safetensors'), options[1])
  assert.equal(initialOption(options, 'absent.safetensors'), undefined)
  assert.equal(initialOption(options, 'absent.gguf'), undefined)
  assert.equal(initialOption(options, null, 'q4_k_m'), undefined)
  assert.deepEqual(
    options.map((o) => [o.value, o.size]),
    [
      ['part-00001-of-00002.gguf', 9],
      ['original', 12],
      ['archive', 24],
    ],
  )
})

test('comparison requires distinct selections and bounded whole repeats before the picker', async () => {
  const { comparisonFields } = await import('../desktop/compare.mjs')
  const ids = ['first', 'second']
  assert.deepEqual(comparisonFields(ids, '2', true, '', ''), {
    models: JSON.stringify(ids), repeat: '2', blind: 'true',
  })
  for (const invalid of [[], ['one'], ['same', 'same'], Array.from('123456789')])
    assert.equal(comparisonFields(invalid, '1', false, '', ''), null)
  for (const invalid of ['', '0', '1.5', '-2', '11', '1e1'])
    assert.equal(comparisonFields(ids, invalid, false, '', ''), null)
  assert.equal(comparisonFields(ids, '1', false, 'key', ' '), null)
  assert.equal(comparisonFields(ids, '1', false, '', 'version'), null)
  const eight = Array.from('12345678')
  assert.deepEqual(comparisonFields(eight, '10', false, ' key ', ' version '), {
    models: JSON.stringify(eight), repeat: '10', blind: 'false', key: 'key', version: 'version',
  })
})

test('optional judging requires an independent confirmed model and pinned runtime', async () => {
  const { comparisonFields, comparisonJudges } = await import('../desktop/compare.mjs')
  const rows = ['a','b','c','a','c'].map((digest,i) => ({
    id:'0193a000-1111-7000-8000-1111ccdd123'+i, content_id:digest.repeat(64), confirmed:i !== 4,
  }))
  const chosen = rows.slice(0,2)
  const ids = chosen.map(m => m.id)
  const judge = rows[2].id
  assert.deepEqual(comparisonJudges(rows,chosen),[rows[2]])
  assert.deepEqual(comparisonJudges(rows,[...chosen,rows[2]]),[])
  assert.deepEqual(comparisonJudges([...rows,rows[2]],chosen),[])
  for (const blind of [true,false]) {
    const fields = comparisonFields(ids,'2',blind,' key ',' v1.2.3 ',judge)
    assert.deepEqual(fields,{models:JSON.stringify(ids),repeat:'2',blind:String(blind),key:'key',version:'v1.2.3',judge})
    assert.equal('judge' in comparisonFields(ids,'2',blind,'key','v1.2.3'),false)
  }
  for (const bad of [...ids, judge.toUpperCase(), 'name', null, false, ''])
    assert.equal(comparisonFields(ids,'1',false,'key','version',bad),null)
  for (const [key,version] of [['',''],['key',''],[' ','v1.2.3']])
    assert.equal(comparisonFields(ids,'1',false,key,version,judge),null)
})

test('gateway port accepts only a canonical local port number', async () => {
  const { validGatewayPort } = await import('../desktop/preferences.mjs')
  for (const input of ['1', '80', '8642', '65535']) assert.equal(validGatewayPort(input), true)
  for (const input of ['', '0', '01', '65536', '+80', '-1', '8.5', '1e3', '80 ', '80\n',
    'default', 'localhost:80', 'https://example.com', '１２３', 80]) {
    assert.equal(validGatewayPort(input), false)
  }
})

test('gateway idle timeout binds canonical minutes or reset to one local profile review', async () => {
  const { validGatewayIdle, idleReviewMatches } = await import('../desktop/preferences.mjs')
  const plan = {
    plan_id: '01900000-0000-7000-8000-000000000013', version: 1, vault_id: 'drive', caller: 'desktop', destination: 'RELIQUARY_HOME/config.toml',
    input: { action: 'gateway_idle', minutes: 30 }, effect: 'change', offline: true,
    network: false, execution: false, disclosure: false, trust_change: false, permanent: false,
    copy_bytes: 0, download_bytes: 0, files: [], plan_hash: 'a'.repeat(64), created_at: 100, expires_at: 1900,
  }
  for (const value of ['1','10','30','1440','default']) {
    const minutes = value === 'default' ? null : Number(value)
    assert.equal(validGatewayIdle(value), minutes !== null)
    const p = { ...plan, input: { ...plan.input, minutes } }
    assert.ok(idleReviewMatches(p, 'drive', value))
    assert.ok(!idleReviewMatches(p, 'other', value))
    assert.ok(!idleReviewMatches(p, 'drive', minutes === null ? '10' : 'default'))
  }
  for (const value of ['0','01','1441','0010','-1','+10','1e2','1.5','30 ','30\n','３０','',30,null]) {
    assert.ok(!validGatewayIdle(value))
    assert.ok(!idleReviewMatches(plan, 'drive', value))
  }
  for (const patch of [{ input: { action: 'gateway_port', minutes: 30 } }, { input: { ...plan.input, minutes: '30' } },
    { input: { ...plan.input, minutes: 15 } }, { input: { ...plan.input, port: 8642 } },
    { inverse: {} }, { network: true }, { permanent: true }, { trust_change: true }, { disclosure: true },
    { execution: true }, { offline: false }, { caller: 'cli' }, { files: [{}] }, { destination: 'other' },
    { plan_id: null }, { plan_hash: 'x' }, { expires_at: 1901 }])
    assert.ok(!idleReviewMatches({ ...plan, ...patch }, 'drive', '30'))
})

test('undo timeout accepts only distinct optional minute settings on this drive', async () => {
  const { undoKind } = await import('../desktop/undo.mjs')
  const plan = (previous, current) => ({
    inverse: { kind: 'gateway_idle', previous, current }, trust_change: false, model: null,
    vault_id: 'drive', default_idle_minutes: 10,
  })
  for (const p of [plan(1,1440), plan(30,null), plan(null,15)])
    assert.equal(undoKind(p,'drive'), 'gateway_idle')
  for (const p of [plan(null,null), plan(1,1), plan(0,10), plan(30,1441), plan('1',2), plan(1,undefined),
    { ...plan(1,2), model: {} }, { ...plan(1,2), trust_change: true }, { ...plan(1,2), default_idle_minutes: 60 }])
    assert.equal(undoKind(p,'drive'), null)
  assert.equal(undoKind(plan(1,2),'other'), null)
})

test('undo offers consent only for history opt-in and refuses unknown or conflicting reviews', async () => {
  const { undoKind } = await import('../desktop/undo.mjs')
  const view = (kind, previous = null, trust_change = false) => ({
    inverse: { kind, previous }, trust_change, model: null, vault_id: 'drive',
  })
  for (const kind of ['chat_history', 'gateway_port', 'default_vault'])
    assert.equal(undoKind(view(kind), 'drive'), kind)
  for (const kind of ['copy_goal', 'priority', 'added', 'restore']) {
    const p = view(kind)
    assert.equal(undoKind(p, 'drive'), null)
    p.model = { id: 'm' }
    if (kind !== 'restore') p.inverse.model = 'm'
    assert.equal(undoKind(p, 'drive'), kind)
    p.trust_change = true
    assert.equal(undoKind(p, 'drive'), null)
  }
  assert.equal(undoKind(view('chat_history', true, true), 'drive'), 'chat_history')
  for (const p of [view('chat_history', true), view('chat_history', false, true),
    view('gateway_port', null, true), view('erase'), view('constructor'),
    { ...view('added'), model: { id: 'm' } }])
    assert.equal(undoKind(p, 'drive'), null)
  assert.equal(undoKind(view('gateway_port'), 'other'), null)
})

import { readFileSync } from 'node:fs'
import { savedAction, savedStatus } from '../desktop/history.mjs'
test('saved checks distinguish an interrupted scan from unresolved damage', () => {
  assert.equal(savedStatus(null), 'unconfirmed')
  assert.equal(savedStatus({ status: 'recent', incomplete_scan: true }), 'savedInterrupted')
  assert.equal(savedStatus({ status: 'unresolved_fault', incomplete_scan: true }), 'unresolved_fault')
  assert.equal(savedStatus({ status: 'recent', last_fault: {} }), 'recent')
  assert.equal(savedStatus({ status: 'verified' }), 'unconfirmed')
})
test('saved activity labels cover the action contract without rendering arbitrary text', () => {
  const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')
  const words = JSON.parse(read('../locales/en/gallery.json'))
  const ids = read('../crates/rlq-actions/src/contract.rs').split('pub fn id(&self)')[1].split('\n}')[0]
  const actions = Array.from(ids.matchAll(/=> "([^"]+)"/g), (match) => match[1])
  assert.ok(actions.length > 40)
  for (const id of [...actions, 'family.entry', 'pack.entry', 'delete.staged'])
    assert.notEqual(savedAction(id, words), words.unknown, id)
  for (const id of ['constructor', '__proto__', '/private/path'])
    assert.equal(savedAction(id, words), words.unknown)
})

import { deletionReviewKind, savedChatRows, chatLocationFields, chatRemovalMatches, chatRemovalReceipt } from '../desktop/manage.mjs'
test('Finder selection takes only the ID and digest of a completed nonempty chat', () => {
  const row = {id:evidenceVault,partial:false,size:101,sha256:evidenceDigest}
  assert.deepEqual(chatLocationFields(row),{chat:row.id,digest:row.sha256})
  for (const extra of [{partial:true},{size:0},{size:2097153},{id:'../other'},{sha256:'0'.repeat(63)},
    {path:'/private'},{text:'private'}]) assert.equal(chatLocationFields({...row,...extra}),null)
})
test('saved chats are bounded, newest first and contain only unique file summaries', () => {
  const first = {id:evidenceVault, partial:false, size:199, sha256:evidenceDigest}
  const last = {...first, id:evidenceVault.replace('0193','0194'), partial:true, size:0}
  assert.deepEqual(savedChatRows({chats:[]}), [])
  const chats = [first,last]
  assert.deepEqual(savedChatRows({chats}), [last,first])
  assert.deepEqual(chats, [first,last])
  for (const extra of [{id:'private'}, {id:first.id.toUpperCase()}, {id:first.id.replace('-7','-4')},
    {size:-1}, {size:1.1}, {size:2097153}, {sha256:'a'.repeat(63)}, {partial:0}, {prompt:'secret'}])
    assert.equal(savedChatRows({chats:[{...first,...extra}]}), null)
  for (const data of [null, {}, {chats,home:'/private'}, {chats:[last,last]},
    {chats:[first,{...first,partial:true}]}, {chats:[null]}, {chats:Array(4097)}])
    assert.equal(savedChatRows(data), null)
})
test('chat removal binds exactly one file, reviewed ID and operation receipt', () => {
  const now = 1700000000
  const row = {id:evidenceVault, partial:false, size:332, sha256:evidenceDigest}
  const plan = {
    version:1, plan_id:evidencePin.model, plan_hash:'d'.repeat(64), created_at:now, expires_at:now+1800,
    caller:'desktop', private_context:evidenceDigest, input:{action:'remove_chat',chat:row.id,partial:false},
    destination:'RELIQUARY_HOME/chat-history', vault_id:null, device:1, directory:2, baseline:evidenceDigest,
    effect:'permanent', offline:true, network:false, execution:false, disclosure:false, trust_change:false,
    permanent:true, download_bytes:0, copy_bytes:0, peak_bytes:0, free_bytes:100,
    files:[{path:'chat-'+row.id+'.json',size:row.size,sha256:row.sha256}],
  }
  const matches = (extra, at = now) => chatRemovalMatches({...plan,...extra}, row, at)
  assert.ok(matches({}))
  assert.ok(!matches({},now-1) && !matches({},now+1800))
  const file = plan.files[0]
  const partial = {...plan,input:{...plan.input,partial:true},files:[{...file,path:'chat-'+row.id+'.partial'}]}
  assert.ok(chatRemovalMatches(partial,{...row,partial:true},now))
  assert.ok(!matches(partial))
  for (const extra of [{files:[]}, {files:[file,file]}, {vault_id:row.id}, {caller:'cli'}, {deletions:[]},
    {input:{action:'clear_history'}}, {input:{...plan.input,chat:plan.plan_id}}, {input:{...plan.input,partial:true}},
    {plan_id:row.id}, {plan_hash:'abc'}, {destination:'/private'}, {effect:'change'}, {permanent:false},
    {network:true}, {execution:true}, {disclosure:true}, {offline:false}, {trust_change:true}, {copy_bytes:1},
    {download_bytes:1}, {peak_bytes:1}, {expires_at:now+1801}]) assert.equal(matches(extra),false)
  for (const extra of [{path:'../'+file.path}, {path:partial.files[0].path}, {size:333}, {sha256:'b'.repeat(64)},
    {content:'text'}]) assert.equal(matches({files:[{...file,...extra}]}),false)
  const receipt = {operation_id:plan.plan_id,removed:1}
  assert.ok(chatRemovalReceipt(receipt,plan))
  for (const bad of [null, {...receipt,removed:2}, {...receipt,operation_id:row.id}, {...receipt,body:'text'}])
    assert.equal(chatRemovalReceipt(bad,plan),false)
})
test('interrupted deletion distinguishes staged files, empty folders and local records', () => {
  const model = '01900000-0000-7000-8000-000000000001'
  const vault = '01900000-0000-7000-8000-000000000002'
  const plan = {
    input: { action: 'finish_deletion', model }, vault_id: vault, caller: 'desktop',
    permanent: true, offline: true, network: false, execution: false, disclosure: false,
    trust_change: false, destination: 'VAULT/.reliquary/staging/delete-' + vault + '-' + model,
    files: [{ path: 'files/weights', size: 7, sha256: 'a'.repeat(64) }],
  }
  const kind = (extra) => deletionReviewKind({ ...plan, ...extra }, vault, model)
  assert.equal(kind({}), 'files')
  assert.equal(kind({ files: [] }), 'folder')
  const destination = 'RELIQUARY_HOME/drives.json'
  assert.equal(kind({ destination, files: [] }), 'record')
  for (const extra of [
    { destination }, { destination: plan.destination + '/other' }, { files: null },
    { vault_id: model }, { input: { action: 'remove', model } },
    { input: { ...plan.input, model: vault } }, { permanent: false }, { caller: 'cli' },
    { offline: false }, { network: true }, { execution: true }, { disclosure: true }, { trust_change: true },
  ]) assert.equal(kind(extra), null)
})

import { tailReviewMatches, canReviewTails } from '../desktop/tails.mjs'
test('extra bytes need the original confirmed model and separate export or discard approval', () => {
  const model = { id: 'model', confirmed: true }
  const scan = { vault_id: 'drive', model, long_files: 1, altered: false }
  assert.ok(canReviewTails(scan, 'drive', model))
  for (const change of [{ altered: true }, { long_files: 0 }, { vault_id: 'other' },
    { model: { ...model, confirmed: false } }, { model: { ...model, id: 'other' } }])
    assert.ok(!canReviewTails({ ...scan, ...change }, 'drive', model))
  const destination = '/private/output/extra-model'
  const write = {
    input: { action: 'export_tails', model: model.id, to: destination }, destination,
    caller: 'desktop', vault_id: 'drive', effect: 'costly', disclosure: true, permanent: false,
    offline: true, execution: false, trust_change: false, network: false,
    files: [{ path: 'files/data', size: 1, sha256: 'a'.repeat(64) }],
  }
  const cut = { ...write, input: { action: 'discard_tails', model: model.id },
    destination: 'VAULT', effect: 'permanent', permanent: true, disclosure: false }
  const match = (plan, folder) => tailReviewMatches(plan, 'drive', model.id, folder)
  assert.ok(match(write, '/private/output'))
  assert.ok(match(cut, null))
  assert.ok(!match(write, null))
  assert.ok(!match(cut, '/private/output'))
  assert.ok(!match(write, '/other'))
  for (const change of [{ network: true }, { offline: false }, { caller: 'cli' },
    { execution: true }, { trust_change: true }, { files: [] }, { vault_id: 'other' },
    { destination: '/other' }, { input: { ...cut.input, model: 'other' } }]) {
    assert.ok(!match({ ...cut, ...change }, null))
    assert.ok(!match({ ...write, ...change }, '/private/output'))
  }
})

import { rescueMatches, recoveryOptions } from '../desktop/recovery.mjs'

test('recovery orders remembered copies first and reserves a different connected spare', () => {
  const drive = (id) => ({ id, path: '/' + id, free: 0 })
  const [a,b,c,d] = ['a','b','c','d'].map(drive)
  const choices = [a,d,b,c,{ ...drive('e'), free: null },{ ...drive('f'), trashed: true }]
  assert.deepEqual(recoveryOptions(choices, a.id, ['c', 'b']), [b,c,d])
  assert.deepEqual(recoveryOptions(choices, a.id, [], [b,c]), [d])
})

test('rescue approval binds the ordered donors to a new copy on the selected spare', () => {
  const vault = (id) => ({ id, path: '/' + id })
  const [a,b,c,d] = ['a','b','c','d'].map(vault)
  const plan = {
    input: { action: 'copy', model: 'm', from: ['/b','/c'], to: '/d' },
    backup: { mode: 'create', source_vault: 'a', content_id: 'content' },
    vault_id: 'd', destination: '/d', caller: 'desktop', offline: true, permanent: false,
    network: false, execution: false, disclosure: false, trust_change: false,
  }
  const matches = (extra, donors = [b,c]) =>
    rescueMatches({ ...plan, ...extra }, { id: 'm', content_id: 'content' }, a, d, donors)
  assert.ok(matches({}))
  for (const donors of [[], [b], [b,b], [c,b], [a,b], [b,d], Array(33).fill(c)])
    assert.ok(!matches({}, donors))
  for (const change of [{ vault_id: 'b' }, { destination: '/a' }, { network: true },
    { permanent: true }, { caller: 'cli' }, { input: { ...plan.input, model: 'other' } },
    { backup: { ...plan.backup, mode: 'repair' } }, { backup: { ...plan.backup, source_vault: 'c' } },
    { backup: { ...plan.backup, content_id: 'other' } }]) assert.ok(!matches(change))
})

import { vaultInspectionMatches, emergencyMatches, emergencyDigest, donorCoverageMatches, recoveryTestMatches } from '../desktop/emergency.mjs'

test('vault inspection accepts only a primary report bound to the saved identity', () => {
  const pin = JSON.parse(JSON.parse(readFileSync(new URL('./contracts/recovery-v1.json', import.meta.url)))['identity.json']).pin
  const expected = 'b'.repeat(64)
  const report = {pin, identity_sha256:expected, intact:true, altered:false, affected_files:[],
    seal_issues:[], deficit:0, deficit_windows:[]}
  assert.ok(vaultInspectionMatches(report,expected))
  for (const patch of [{pin:null},{identity_sha256:'f'.repeat(64)},{altered:true},{intact:1},
    {affected_files:null},{seal_issues:[null]},{deficit:1},{recovery_test:{}},{donor_coverage:{}}])
    assert.ok(!vaultInspectionMatches({...report,...patch},expected))
})

test('reconstruction results must agree with the original inspection and combined deficit', () => {
  const pin = JSON.parse(JSON.parse(readFileSync(new URL('./contracts/recovery-v1.json', import.meta.url)))['identity.json']).pin
  const expected = 'a'.repeat(64)
  const report = {pin, identity_sha256:expected, intact:false, altered:false, damaged_blocks:3,
    repair_blocks_damaged:0, external_index:true, deficit:1, deficit_windows:[{window:0,blocks:1}]}
  const check = (patch, donors=[]) => recoveryTestMatches({...report,...patch},{report,expected,donors})
  const short = {blocks_verified:false, reconstructed_blocks:null}
  const pass = {blocks_verified:true, reconstructed_blocks:2}
  const donor_coverage = {donors:1,missing_blocks:0,deficit_windows:[]}
  assert.ok(check({recovery_test:short}))
  assert.ok(!check({recovery_test:pass}))
  assert.ok(!check({recovery_test:short, altered:true}))
  assert.ok(!check({recovery_test:short, pin:{...pin,record:expected}}))
  assert.ok(!check({recovery_test:short, deficit_windows:[]}))
  assert.ok(!check({recovery_test:short, unexpected_files:1}))
  const affected_files = [{path:'files/one',reason:'changed',actual_bytes:42,expected_bytes:42}]
  const prior = {...report,affected_files}
  assert.ok(!recoveryTestMatches({...prior,recovery_test:short,
    affected_files:[{...affected_files[0],path:'files/two'}]}, {expected,report:prior,donors:[]}))
  const good = {donor_coverage,recovery_test:pass}
  assert.ok(check(good,['one']))
  assert.ok(!check(good))
  assert.ok(!check(good,['one','two']))
  for (const invalid of [short, null, {...pass,extra:true}, {...pass,blocks_verified:1},
    ...[null,-1,4,1.1,'1'].map(reconstructed_blocks => ({...pass,reconstructed_blocks}))])
    assert.ok(!check({...good,recovery_test:invalid},['one']))
})

test('read-only donor coverage stays bound to the independent inspection and distinct blocks', () => {
  const pin = JSON.parse(JSON.parse(readFileSync(new URL('./contracts/recovery-v1.json', import.meta.url)))['identity.json']).pin
  const expected = 'a'.repeat(64)
  const report = {pin, identity_sha256:expected, intact:false, altered:false, damaged_blocks:7,
    repair_blocks_damaged:5, external_index:true, deficit:4,
    deficit_windows:[{window:0,blocks:1},{window:2,blocks:3}]}
  const state = {report,expected,donors:['/one','/two']}
  const row = {window:2,blocks:2}
  const donor_coverage = {donors:2,missing_blocks:2,deficit_windows:[row]}
  const reply = {...report,donor_coverage}
  const valid = (patch, change) => donorCoverageMatches({...reply,...patch},{...state,...change})
  assert.ok(valid({}))
  assert.ok(valid({donor_coverage:{donors:2,missing_blocks:0,deficit_windows:[]}}))
  const unknown = {...report,deficit:null,deficit_windows:null,damaged_blocks:null,repair_blocks_damaged:null,
    external_index:false}
  assert.ok(valid(unknown,{report:unknown}))
  assert.ok(!valid({}, {donors:['/one']}))
  assert.ok(!valid({}, {expected:'b'.repeat(64)}))
  for (const field of Object.keys(pin)) assert.ok(!valid({pin:{...pin,[field]:'changed'}}))
  for (const change of [{identity_sha256:'b'.repeat(64)}, {altered:true}, {intact:true},
    {deficit:2}, {donor_coverage:null}, {damaged_blocks:6}]) assert.ok(!valid(change))
  for (const change of [{donors:1},{donors:'2'},{missing_blocks:1},{missing_blocks:-1},{extra:true},
    ...[[], null, [null], [{window:0,blocks:2}], [{window:3,blocks:2}],
      [{window:2,blocks:1},{window:2,blocks:1}], [{window:2,blocks:1},{window:0,blocks:1}],
      [{window:2,blocks:1.5},{window:3,blocks:0.5}], [row,{window:3,blocks:0}]]
      .map(deficit_windows => ({deficit_windows}))])
    assert.ok(!valid({donor_coverage:{...donor_coverage,...change}}))
})

test('independent restore requires a complete separately retained identity digest', () => {
  assert.equal(emergencyDigest('  ' + 'FA'.repeat(32) + '\n'), 'fa'.repeat(32))
  for (const text of ['', '0'.repeat(63), 'a'.repeat(65), 'Z'.repeat(64), 'a'.repeat(32)+' '+'a'.repeat(32)])
    assert.equal(emergencyDigest(text), null)
})

test('detached restore binds the inspection, signed identity, ordered picks and new child path', () => {
  const expected = 'a'.repeat(64)
  const s = { model: '/source', evidence: '/proof', donors: ['/one','/two'], folder: '/healthy', expected,
    report: { pin: { vault: 'vault', fingerprint: 'key' }, identity_sha256: expected, altered: false } }
  const destination = '/healthy/Recovered model'
  const p = { caller: 'desktop', network: false, offline: true, execution: false, disclosure: false,
    trust_change: false, permanent: false, vault_id: 'vault', private_context: 'key', destination,
    input: { action: 'restore', to: destination, evidence: s.evidence, model: s.model,
      identity_sha256: expected, from: s.donors } }
  assert.ok(emergencyMatches(p,s))
  assert.ok(!emergencyMatches(p,{...s,vault:"/vault"}))
  for (const change of [{caller:'rlq-recover'}, {vault_id:'other'}, {private_context:'changed'},
    {destination:'/elsewhere'}, {network:true}, {execution:true}, {offline:false}, {trust_change:true},
    {permanent:true}, {disclosure:true}]) assert.ok(!emergencyMatches({...p,...change},s))
  for (const change of [{action:'copy'}, {to:'/elsewhere'}, {evidence:'/other'}, {model:'/other'},
    {identity_sha256:null}, {from:[]}, {from:['/two','/one']}, {from:['/one','/two','/extra']}])
    assert.ok(!emergencyMatches({...p,input:{...p.input,...change}},s))
  for (const change of [{altered:true}, {identity_sha256:'b'.repeat(64)}])
    assert.ok(!emergencyMatches(p,{...s,report:{...s.report,...change}}))
  assert.ok(emergencyMatches({...p,input:{...p.input,from:[]}},{...s,donors:[]}))
})

import { kitPublicKey, kitPlanMatches, kitReportMatches, kitInventoryMatches, kitRemovalMatches } from '../desktop/kits.mjs'
const kitFixture = JSON.parse(readFileSync(new URL('./contracts/kit-v1.json', import.meta.url)))
const kitDetail = {
  key: kitFixture.key, id: kitFixture.id, source: '/media', bytes: 246, present: false,
  targets: ['x86_64-pc-windows-msvc'],
  missing: ['aarch64-apple-darwin', 'x86_64-apple-darwin', 'aarch64-unknown-linux-musl', 'x86_64-unknown-linux-musl'],
}
test('kit verification requires a canonical public key and an exact non-executing report', () => {
  const { key, id, targets, missing } = kitDetail
  assert.equal(kitPublicKey(' '+key+'\n'), key)
  for (const bad of ['', key.slice(0,-1), key.slice(0,-2)+'Z=', key.slice(8), key+'\u200b', key+'\n'+key])
    assert.equal(kitPublicKey(bad), null)
  const report = { id, verified: true, execution: false, qualified: false, targets, missing,
    archive_sha256: JSON.parse(kitFixture['kit.json']).sha256, archive_bytes: 5 }
  assert.ok(kitReportMatches(report,id))
  for (const change of [{verified:false},{execution:true},{qualified:true},{id:'b'.repeat(64)},
    {archive_sha256:''},{archive_bytes:0},{targets:[]},{missing:[]},{targets:[...targets,...missing]},
    {targets:['not-a-platform']}]) assert.ok(!kitReportMatches({...report,...change},id))
})
test('kit approval requires a dedicated offline plan for the picked media and vault', () => {
  const d = { id: 'vault', path: '/vault' }
  const plan = { caller:'desktop', offline:true, network:false, disclosure:false, execution:false,
    permanent:false, trust_change:true, input:{action:'add_kit'}, kit:kitDetail,
    destination:d.path, vault_id:d.id, copy_bytes:kitDetail.bytes }
  const check = (p) => kitPlanMatches(p,d,kitDetail.source,kitDetail.key)
  assert.ok(check(plan))
  assert.ok(check({...plan,copy_bytes:0,kit:{...kitDetail,present:true}}))
  for (const change of [{caller:'cli'},{offline:false},{network:true},{execution:true},{disclosure:true},
    {permanent:true},{trust_change:false},{input:{action:'copy'}},{kit:null},{destination:'/other'},
    {vault_id:'other'},{copy_bytes:0}]) assert.ok(!check({...plan,...change}))
  for (const change of [{source:'/elsewhere'},{key:'other'},{id:'abc'},{present:true},{missing:[]}])
    assert.ok(!check({...plan,kit:{...kitDetail,...change}}))
})

test('kit inventory separates pending removals from stored kits and rejects ambiguous IDs', () => {
  const rows = Array.from({length:512}, (_,i) => ({
    id:i.toString(16).padStart(64,'0'), verified:false, ...i >= 256 ? {pending:true} : {}
  }))
  assert.ok(kitInventoryMatches(rows))
  for (const extra of [{pending:false},{pending:1},{verified:true},{id:'bad'},{key:'private'}])
    assert.ok(!kitInventoryMatches([{...rows[0], ...extra}]))
  assert.ok(!kitInventoryMatches([rows[0],{...rows[0],pending:true}]))
  assert.ok(!kitInventoryMatches([...rows.slice(0,256), {id:rows[256].id,verified:false}]))
  assert.ok(!kitInventoryMatches([...rows.slice(256), {...rows[0],pending:true}]))
})

test('kit removal binds the exact scope, signer and stage, including exhausted cleanup', () => {
  const uuid = n => '0193a000-1111-7000-8000-1111ccdd123'+n
  const drive=uuid(1), id=kitFixture.id, signer='f'.repeat(64)
  const input={action:'remove_kit',id,signer}
  const files=[{path:'kit.json',size:134,sha256:id},{path:'kit.sig',size:88,sha256:'a'.repeat(64)},
    {path:'kit.tar.gz',size:5,sha256:'b'.repeat(64)}]
  const plan={version:1,plan_id:uuid(2),created_at:1700000000,expires_at:1700001800,caller:'desktop',
    private_context:'a'.repeat(64),input,destination:'VAULT/recovery/kit-'+id,vault_id:drive,device:1,directory:2,
    baseline:'b'.repeat(64),effect:'permanent',offline:true,network:false,execution:false,disclosure:false,
    trust_change:false,permanent:true,download_bytes:0,copy_bytes:0,peak_bytes:0,free_bytes:2**32,
    files,plan_hash:'0'.repeat(64),kit_removal:{last:true,staged:false}}
  const check=(p,pending=false)=>kitRemovalMatches(p,{drive,id,signer,pending})
  assert.ok(check(plan))
  for (const key of Object.keys(plan)) {
    const partial = {...plan}
    delete partial[key]
    assert.ok(!check(partial),key)
  }
  for (const change of [{caller:'cli'},{offline:false},{network:true},{trust_change:true},{execution:true},
    {permanent:false},{effect:'change'},{destination:'/other'},{vault_id:uuid(3)},{remote:{}},{kit_removal:{staged:false}},
    {input:{...input,signer:id}},{input:{...input,id:signer}},{files:[]},{files:[files[0],files[1],files[0]]}])
    assert.ok(!check({...plan,...change}))
  const pending={...plan,kit_removal:{last:false,staged:true},destination:'VAULT/.reliquary/staging/remove-kit-'+uuid(3)}
  for (const subset of [files,files.slice(1),[]]) assert.ok(check({...pending,files:subset},true))
  assert.ok(!check(pending))
  assert.ok(check(plan,true)) // Interruption before renaming still requires all files.
  assert.ok(!check({...plan,files:[]},true))
  assert.ok(!check({...pending,files:[...files].reverse()},true))
  assert.ok(!check({...pending,destination:pending.destination+'/kit.json'},true))
  for (const change of [{path:'../kit.json'},{sha256:signer},{size:0}])
    assert.ok(!check({...pending,files:[{...files[0],...change}]},true))
})

import { runtimeMatches, runtimeReleaseMatches, availableRuntimeSelections } from '../desktop/runtimes.mjs'

const storedRuntime = {
  target: 'macos-arm64-metal', execution: false, manifest_sha256: 'f'.repeat(64),
  static_dependencies: 'unresolved', commit: 'a'.repeat(40), recovery_verified: false,
}
const runtimeRow = {
  version: 'v1.2.3', directories: [storedRuntime.target], verified: false,
  source_present: false, source: null, inventories: [storedRuntime],
}
const runtimeData = {
  checked_online: false, vault_id: 'drive', engine_versions: [runtimeRow],
  conversion_kits: [], pending_removals: [],
}
test('runtime inventory distinguishes unchecked directories from signed target records', () => {
  const matches = (row, checked = true) =>
    runtimeMatches({...runtimeData,engine_versions:[row]}, 'drive', checked, false)
  assert.ok(matches(runtimeRow))
  assert.ok(!matches(runtimeRow,false))
  assert.ok(matches({...runtimeRow,inventories:[]},false))
  for (const change of [{source_present:true},{verified:true},{inventories:[]},{directories:['other']}])
    assert.ok(!matches({...runtimeRow,...change}))
  for (const change of [{execution:true},{cache_key:'private'},{target:'other'},{manifest_sha256:''},
    {release_comparison:'sha256_matched'}, {static_dependencies:'ready'}])
    assert.ok(!matches({...runtimeRow,inventories:[{...storedRuntime,...change}]}))
  assert.ok(!runtimeMatches(runtimeData,'other',true,false))
  assert.ok(!runtimeMatches(runtimeData,'drive',true,true))
  assert.ok(!runtimeMatches({...runtimeData,latest:{}},'drive',true,false))
})
test('online inventory binds the release tag and distinguishes missing assets from absent digests', () => {
  const group = {complete:false,missing:['macos-arm64-metal'],without_digest:['windows-x64-cpu']}
  const latest = {tag:'v1.2.0',commit:'b'.repeat(40),tag_commit_checked:true,annotation_sha:null,
    standard:group,extended:group}
  assert.ok(runtimeReleaseMatches(latest))
  assert.ok(runtimeMatches({...runtimeData,checked_online:true,latest},'drive',true,true))
  const complete = {complete:true,missing:[],without_digest:[]}
  assert.ok(runtimeReleaseMatches({...latest,standard:complete,extended:complete}))
  for (const change of [{tag:'nightly'},{tag_commit_checked:false},{commit:'main'},{annotation_sha:'x'},
    {standard:{...group,complete:true}},{extended:complete},{standard:{...group,candidates:[]}},
    {standard:{...group,without_digest:group.missing}},{extended:{...group,missing:['unknown']}}])
    assert.ok(!runtimeReleaseMatches({...latest,...change}))
})

test('runtime download choices require the entire listed selection, including CUDA companions', () => {
  const all = installTargets('extended')
  const choices = missing => availableRuntimeSelections({extended:{missing}})
  assert.deepEqual(choices(all), [])
  assert.deepEqual(choices(all.filter(id => id !== 'linux-x64-cuda')), [])
  assert.deepEqual(choices(all.filter(id => !id.startsWith('linux-x64-cuda'))), ['linux-x64-cuda'])
  assert.deepEqual(choices(all.filter(id => id !== 'macos-arm64-metal')), ['macos-arm64-metal'])
  assert.ok(choices(['linux-x64-cudart']).includes('standard'))
  assert.ok(!choices(['linux-x64-cudart']).includes('extended'))
  assert.ok(!choices(['linux-x64-cudart']).includes('linux-x64-cuda'))
  assert.deepEqual(choices([]), availableRuntimeSelections())
})

test('desktop release coverage accepts all supported platform IDs from the engine matrix', () => {
  const source = readFileSync(new URL('../crates/rlq-engine/src/release.rs',import.meta.url),'utf8')
  const ids = (part) => [...part.matchAll(/"((?:windows|linux|macos)-(?:arm64|x64)-[a-z]+)"/g)].map((m) => m[1])
  const standard = ids(source.split('pub const EXTRA')[0])
  const extended = ids(source.split('fn asset_name')[0])
  assert.equal(standard.length,5)
  assert.equal(extended.length,17)
  assert.ok(runtimeReleaseMatches({tag:'v1.2.0',commit:'a'.repeat(40),tag_commit_checked:true,
    annotation_sha:'b'.repeat(40),standard:{complete:false,missing:standard,without_digest:[]},
    extended:{complete:false,missing:extended,without_digest:[]}}))
})
test('runtime comparison requires the same signed commit and never treats a conversion kit as qualified', () => {
  const group = {complete:true,missing:[],without_digest:[]}
  const latest = {tag:runtimeRow.version,commit:storedRuntime.commit,tag_commit_checked:true,
    annotation_sha:null,standard:group,extended:group}
  const signed = {...storedRuntime,release_comparison:'sha256_matched'}
  const row = {...runtimeRow,inventories:[signed],source_present:true,source_commit_matched:true,
    source:{commit:latest.commit,manifest_sha256:'c'.repeat(64),execution:false,recovery_verified:true}}
  const kit = {target:'aarch64-apple-darwin',release:latest.tag,execution:false}
  const evidence = {...kit,manifest_sha256:'e'.repeat(64),qualified:false,recovery_verified:true}
  const matches = (version,proof) => runtimeMatches({...runtimeData,latest,checked_online:true,
    engine_versions:[version],conversion_kits:[{...kit,evidence:proof}]},'drive',true,true)
  assert.ok(matches(row,evidence))
  assert.ok(!matches({...row,source_commit_matched:false},evidence))
  assert.ok(!matches({...row,inventories:[{...signed,commit:'b'.repeat(40)}]},evidence))
  assert.ok(!matches(row,{...evidence,qualified:true}))
  assert.ok(!matches(row,{...evidence,execution:true}))
  assert.ok(!matches(row,{...evidence,target:'other'}))
})

import { conversionMatches, installMatches, installTargets, runtimePlanMatches } from '../desktop/runtimes.mjs'

test('space budgets bind signed runtime scope and deduct peak costs before models and backups', () => {
  const selection = 'macos-arm64-metal', version = 'v1.2.3'
  const fields = {drive:'current',mode:'folder',version,selection,size:'6GB',uses:'writing,coding'}
  const engine = {version,commit:'a'.repeat(40),targets:[selection],installed:false,reuse_staged:false,
    missing_digests:['source.tar.gz','llama-v1.2.3-bin-macos-arm64.tar.gz']}
  const copies = [{peak_bytes:500000000,proposed:true}]
  const recommendations = [{covers:['coding'],additional:false,present:true,peak_bytes:8e9},
    {covers:['writing'],additional:false,present:false,peak_bytes:1e9}]
  const plan = {engine,engine_bytes:2e9,engine_shortfall_bytes:0,volume:null,refresh_required:true,
    destination_verified:false,capacity_bytes:6e9,reserve_bytes:2**31,new_peak_bytes:1e9,
    observed_utc:'2026-12-01',extra_device_bytes:0,uses:['coding','writing'],uncovered:[],copies,recommendations}
  const reply = {plan,signer:'f'.repeat(64)}
  const valid = (change,request = fields) => runtimePlanMatches({...reply,plan:{...plan,...change}},request)
  assert.ok(valid({}))
  assert.ok(valid({engine:{...engine,reuse_staged:true}}))
  const installed = {engine:{...engine,installed:true},engine_bytes:0}
  assert.ok(valid(installed,{...fields,mode:'installed'}))
  assert.ok(!valid(installed))
  assert.ok(!valid({...installed,engine_bytes:1},{...fields,mode:'installed'}))
  const volume = {vault_id:'second',available_bytes:8e9,budget_bytes:6e9-2**31,proposed_bytes:500000000,
    same_volume:false,shared_backing_detected:false,independence_confirmed:true,allocation_unit:4096}
  const second = {...fields,target:'second'}
  assert.ok(valid({volume},second))
  assert.ok(!valid({volume}))
  assert.ok(!valid({},second))
  for (const change of [{vault_id:'wrong'},{budget_bytes:6e9},{available_bytes:5e9},{proposed_bytes:0},
    {same_volume:true},{independence_confirmed:false},{shared_backing_detected:true}])
    assert.ok(!valid({volume:{...volume,...change}},second))
  const tight = {capacity_bytes:1e9,engine_shortfall_bytes:2e9,new_peak_bytes:0,copies:[],recommendations:[]}
  assert.ok(valid(tight,{...fields,size:'1GB'}))
  assert.ok(!valid({...tight,engine_shortfall_bytes:0},{...fields,size:'1GB'}))
  assert.ok(!valid({...tight,copies},{...fields,size:'1GB'}))
  for (const change of [{version:'v1.2.4'},{commit:null},{installed:true},{targets:[]},
    {targets:[selection,selection]},{missing_digests:['other.zip']},{execution:true}])
    assert.ok(!valid({engine:{...engine,...change}}))
  for (const change of [{folder:'/private/path'},{engine_bytes:0},{engine_bytes:3e9},{engine_bytes:NaN},{new_peak_bytes:0},
    {reserve_bytes:0},{destination_verified:true},{uses:['vision']},{refresh_required:false}])
    assert.ok(!valid(change))
  for (const change of [{signer:'invalid'},{folder:'/private/path'},{key:'public'}])
    assert.ok(!runtimePlanMatches({...reply,...change},fields))
  for (const option of ['standard','extended','linux-x64-cuda']) {
    const targets = installTargets(option)
    const bundle = {...engine,targets,missing_digests:[]}
    assert.ok(valid({engine:bundle},{...fields,selection:option}))
    assert.ok(!valid({engine:{...bundle,targets:targets.slice(0,-1)}},{...fields,selection:option}))
  }
})
import { shrinkToolMatches, shrinkChoices } from '../desktop/runtimes.mjs'
import { shrinkOutputMatches, shrinkChildren, shrinkMatrixMatches, shrinkLayout } from '../desktop/readiness.mjs'

test('saved shrink options require matching local identities, evidence and room for retained files', () => {
  const parent = {id:'0193a000-1111-7000-8000-1111ccdd1234',content_id:'a'.repeat(64),confirmed:true}
  const child = {id:'0193a000-1111-7000-8000-1111ccdd1235',content_id:'b'.repeat(64),total_bytes:85,confirmed:true}
  const pair = {id:child.id,content_id:child.content_id}
  const evidence = {parent_content_id:parent.content_id,children:[pair]}
  const target = {retained_bytes:5,weight_ceiling_bytes:80}
  const choices = (data, models = [parent,child]) => shrinkChildren(data,models,parent,target)
  assert.deepEqual(choices(evidence),[child])
  assert.deepEqual(choices({...evidence,children:[]}),[])
  assert.deepEqual(choices(evidence,[parent,{...child,total_bytes:86}]),[{...child,total_bytes:86}])
  for (const change of [{total_bytes:5},{confirmed:false},{content_id:'d'.repeat(64)}])
    assert.deepEqual(choices(evidence,[parent,{...child,...change}]),[])
  assert.equal(choices({...evidence,parent_content_id:child.content_id}),null)
  assert.equal(choices({...evidence,children:[pair,pair]}),null)
  assert.equal(choices({...evidence,children:[parent]}),null)
  assert.equal(choices(evidence,[parent,child,child]),null)
})

test('GGUF layout lower bounds gate output checks independently of inspection tools', () => {
  const status = (minimum_layout_bytes,weight_ceiling_bytes=80) =>
    shrinkLayout({minimum_layout_bytes,weight_ceiling_bytes})
  assert.equal(status(null),'unsupported')
  assert.equal(status(81),'blocked')
  assert.equal(status(1,0),'blocked')
  assert.equal(status(80),'possible')
  assert.equal(status(1),'possible')
  for (const invalid of [undefined,0,-1,1.5,'10',false,Number.MAX_SAFE_INTEGER+1])
    assert.equal(status(invalid),null)
  assert.equal(status(1,-1),null)
})

test('importance matrices require one eligible model, bounded evidence and exact structural matches', () => {
  const model = '0193a000-1111-7000-8000-1111ccdd1234', content = 'a'.repeat(64)
  const fields = {model,content,on:'4GB',context:'512'}
  const target = {context:512,hypothetical:true,kv_bytes:512,memory_ceiling_bytes:99,weight_ceiling_bytes:99,minimum_layout_bytes:80,
    retained_bytes:5,repair_at_ceiling_bytes:256,peak_with_reserve_bytes:2**31+4096}
  const matrix = {sha256:'b'.repeat(64),model_sha256:'c'.repeat(64),hashes_matched:false,bytes:512,
    private_sha256:'d'.repeat(64),private_bytes:480,entries:1,matched_tensors:1,chunk_count:1,chunk_size:8}
  const report = {model_id:model,parent_content_id:content,input_kind:'gguf',eligible_precision:true,
    matrix_check_available:true,tensor_count:2,original_bytes:105,weight_bytes:100,execution:false,
    quantizer_verified:false,conversion_kit_verified:false,workspace_bytes:null,output_bytes:null,
    free_bytes:2**31+5000,budget_bytes:5000,importance_matrix:matrix}
  const check = (patch = {}) => shrinkMatrixMatches({...report,target,...patch},fields)
  assert.ok(check())
  assert.ok(shrinkMatrixMatches(report,fields))
  assert.ok(check({importance_matrix:{...matrix,private_bytes:matrix.bytes}}))
  for (const field of ['private_bytes','private_sha256']) {
    const incomplete = {...matrix}
    delete incomplete[field]
    assert.equal(check({importance_matrix:incomplete}),false)
  }
  for (const minimum_layout_bytes of [null,100]) assert.ok(check({target:{...target,minimum_layout_bytes}}))
  for (const minimum_layout_bytes of [undefined,0,-1,0.5,'80',false])
    assert.equal(check({target:{...target,minimum_layout_bytes}}),false)
  const expected = {...fields,model_sha256:matrix.model_sha256,imatrix_sha256:matrix.sha256}
  const matched = {...report,importance_matrix:{...matrix,hashes_matched:true}}
  assert.ok(shrinkMatrixMatches(matched,expected))
  assert.ok(shrinkMatrixMatches(matched,{...expected,model_sha256:matrix.model_sha256.toUpperCase()}))
  assert.equal(shrinkMatrixMatches(report,expected),false)
  assert.equal(shrinkMatrixMatches(matched,fields),false)
  for (const bad of [{model_sha256:null},{imatrix_sha256:undefined},{model_sha256:undefined},
    {imatrix_sha256:content},{model_sha256:content},{model_sha256:matrix.sha256,imatrix_sha256:matrix.model_sha256},
    {model_sha256:matrix.model_sha256+' '},{imatrix_sha256:'short'},{imatrix_sha256:matrix.private_sha256}]) {
    assert.equal(shrinkMatrixMatches(matched,{...expected,...bad}),false)
    assert.equal(shrinkMatrixMatches(report,{...expected,...bad}),false)
  }
  for (const patch of [{execution:true},{model_id:content},{parent_content_id:matrix.sha256},{eligible_precision:false},
      {matrix_check_available:false},{input_kind:'safetensors'},{importance_matrix:null},{candidate:{}},
      {output_bytes:1},{quantizer_verified:true},{workspace_bytes:1},{conversion_kit_verified:true},
      {target:{...target,context:128}},{target:{...target,hypothetical:false}},{target:{...target,path:'x'}}])
    assert.equal(check(patch),false)
  for (const patch of [{sha256:'bad'},{model_sha256:'wrong'},{hashes_matched:0},{bytes:0},{bytes:2**30+1},{entries:0},{entries:2},
      {private_sha256:null},{private_sha256:'D'.repeat(64)},{private_sha256:'d'.repeat(63)},{private_sha256:'g'.repeat(64)},
      {private_bytes:0},{private_bytes:1.5},{private_bytes:'480'},{private_bytes:matrix.bytes+1},
      {matched_tensors:0},{entries:3,matched_tensors:3},{chunk_count:0},{chunk_size:2**32},
      {chunk_count:1.1},{chunk_size:'8'},{dataset:'private'}])
    assert.equal(check({importance_matrix:{...matrix,...patch}}),false)
})

test('candidate estimates bind GGUF bytes, retained notices and exact child without launch or provenance claims', () => {
  const model = '0193a000-1111-7000-8000-1111ccdd1234', child = '0193a000-1111-7000-8000-1111ccdd1235'
  const content = 'a'.repeat(64), childContent = 'b'.repeat(64)
  const fields = {model,content,on:'32GB Mac',context:'512'}
  const derived = {...fields,child,childContent,childBytes:85}
  const estimate = {context:512,weights_bytes:80,auxiliary_bytes:0,kv_bytes:512,
    minimum_bytes:2**30+592,qualified:false,shortfall_bytes:0,shorter_context:null,
    usable_system_bytes:2**31,usable_graphics_bytes:0,rating:'system'}
  const target = {hypothetical:true,context:512,kv_bytes:512,memory_ceiling_bytes:99,weight_ceiling_bytes:99,minimum_layout_bytes:80,
    retained_bytes:5,repair_at_ceiling_bytes:256,peak_with_reserve_bytes:2**31+4096}
  const candidate = {projected_content_id:childContent,sha256:'c'.repeat(64),estimate,
    repair_bytes:256,peak_with_reserve_bytes:2**31+4096,measured:false}
  const result = {matrix_check_available:true,parent_content_id:content,model_id:model,input_kind:'gguf',execution:false,eligible_precision:true,
    quantizer_verified:false,conversion_kit_verified:false,weight_bytes:100,original_bytes:105,tensor_count:1,
    free_bytes:2**31+8192,budget_bytes:8192,workspace_bytes:null,output_bytes:80,target,candidate}
  const sealed = {...result,candidate:{...candidate,derived_model_id:child}}
  assert.ok(shrinkOutputMatches(result,fields))
  assert.ok(shrinkOutputMatches(sealed,derived))
  for (const minimum_layout_bytes of [undefined,null,0,-1,0.5,'80',81,100]) {
    const change = {target:{...target,minimum_layout_bytes}}
    assert.equal(shrinkOutputMatches({...result,...change},fields),false)
    assert.equal(shrinkOutputMatches({...sealed,...change},derived),false)
  }
  assert.equal(shrinkOutputMatches(result,derived),false)
  assert.equal(shrinkOutputMatches(sealed,fields),false)
  for (const change of [{child:model},{childContent:content},{childBytes:84},{context:513},{on:undefined}])
    assert.equal(shrinkOutputMatches(sealed,{...derived,...change}),false)
  for (const change of [{execution:true},{workspace_bytes:0},{output_bytes:79},{model_id:child},{original_bytes:101},
    {parent_content_id:childContent},{eligible_precision:false},{quantizer:{}},{candidate:null},{target:null},
    {free_bytes:0},{input_kind:'safetensors'},{history:true}])
    assert.equal(shrinkOutputMatches({...result,...change},fields),false)
  for (const change of [{measured:true},{projected_content_id:content},{sha256:'bad'},{repair_bytes:999},
    {peak_with_reserve_bytes:12},{peak_with_reserve_bytes:result.free_bytes+1}])
    assert.equal(shrinkOutputMatches({...result,candidate:{...candidate,...change}},fields),false)
  for (const change of [{rating:'too_large'},{qualified:true},{context:256},{weights_bytes:81},{kv_bytes:null},
    {minimum_bytes:0},{shortfall_bytes:3},{usable_system_bytes:100}])
    assert.equal(shrinkOutputMatches({...result,candidate:{...candidate,estimate:{...estimate,...change}}},fields),false)
})

test('shrink options require stored source, omit pending removals and bind CUDA companions', () => {
  const version = 'v1.2.3', drive = 'drive', target = 'aarch64-apple-darwin'
  const row = {version,verified:false,source_present:true,source:null,inventories:[],
    directories:['linux-x64-cuda','linux-x64-cudart','macos-arm64-metal','windows-arm64-cuda']}
  const kit = {release:version,target,execution:false,source_present:true,evidence:null}
  const data = {vault_id:drive,engine_versions:[row],conversion_kits:[kit],checked_online:false,pending_removals:[]}
  const options = (tool,change = {}) => shrinkChoices({...data,...change},drive,tool)
  assert.deepEqual(options('conversion'),[{version,target}])
  assert.deepEqual(options('quantizer'),[{version,target:'linux-x64-cuda'},{version,target:'macos-arm64-metal'}])
  for (const tool of ['conversion','quantizer']) {
    assert.deepEqual(options(tool,{pending_removals:[version]}),[])
    assert.deepEqual(options(tool,{engine_versions:[{...row,source_present:false}]}),[])
    assert.equal(options(tool,{vault_id:'other'}),null)
    assert.equal(options(tool,{checked_online:true}),null)
  }
  assert.equal(options('conversion',{conversion_kits:[kit,kit]}),null)
  assert.equal(options('quantizer',{engine_versions:[row,row]}),null)
})

test('shrink proof is static, bound to the exact parent and scoped to just one tool', () => {
  const model = '0193a000-1111-7000-8000-1111ccdd1234', content = 'a'.repeat(64)
  const signer = 'b'.repeat(64), version = 'v1.2.3', target = 'aarch64-apple-darwin'
  const fields = {tool:'conversion',version,target,signer,model,content,on:'32GB Mac',context:'512'}
  const proof = {release:version,target,signer_sha256:signer,manifest_sha256:'c'.repeat(64),source_sha256:'d'.repeat(64)}
  const kit = {...proof,python:'3.12.1',qualified:false}
  const base = {model_id:model,parent_content_id:content,execution:false,original_bytes:100,weight_bytes:80,
    tensor_count:1,free_bytes:5000,budget_bytes:0,workspace_bytes:null,output_bytes:null,quantizer_verified:false}
  const safe = {...base,matrix_check_available:false,input_kind:'safetensors',eligible_precision:false,conversion_kit_verified:true,conversion_kit:kit}
  const quant = {...proof,target:'macos-arm64-metal',imports_matched:true,executable_sha256:'e'.repeat(64),
    companion_sha256:null,startup_code_bytes:50,session_peak_bytes:8192,startup_library_count:2,
    cache_verified:false,cache_peak_bytes:4096,qualification:'unqualified',build:null}
  const gguf = {...base,matrix_check_available:true,input_kind:'gguf',eligible_precision:true,conversion_kit_verified:false,quantizer:quant,
    target:{context:512,hypothetical:true,kv_bytes:12,memory_ceiling_bytes:0,weight_ceiling_bytes:0,minimum_layout_bytes:null,
      retained_bytes:0,repair_at_ceiling_bytes:0,peak_with_reserve_bytes:0}}
  const selected = {...fields,tool:'quantizer',target:quant.target}
  for (const [check,request] of [[safe,fields],[gguf,selected]]) {
    assert.ok(shrinkToolMatches(check,request))
    for (const change of [{execution:true},{quantizer_verified:true},{parent_content_id:signer},{model_id:'other'},
      {output_bytes:1},{workspace_bytes:1},{candidate:{}},{eligible_precision:!check.eligible_precision},
      {conversion_kit_verified:!check.conversion_kit_verified},{network:true},{history:true}])
      assert.equal(shrinkToolMatches({...check,...change},request),false)
    for (const change of [{version:'v1.2.4'},{signer:content},{content:signer},{target:'other'},{tool:'invalid'}])
      assert.equal(shrinkToolMatches(check,{...request,...change}),false)
  }
  for (const minimum_layout_bytes of [null,10,81])
    assert.ok(shrinkToolMatches({...gguf,target:{...gguf.target,minimum_layout_bytes}},selected))
  for (const minimum_layout_bytes of [undefined,0,-1,0.5,'80',false,Number.MAX_SAFE_INTEGER+1])
    assert.equal(shrinkToolMatches({...gguf,target:{...gguf.target,minimum_layout_bytes}},selected),false)
  for (const change of [{qualified:true},{python:'unknown'},{source_sha256:'bad'},{manifest_sha256:''}])
    assert.equal(shrinkToolMatches({...safe,conversion_kit:{...kit,...change}},fields),false)
  for (const change of [{imports_matched:1},{imports_matched:false},{startup_code_bytes:null},{startup_code_bytes:-1},{executable_sha256:'bad'},{companion_sha256:signer},
    {session_peak_bytes:null},{session_peak_bytes:undefined},{session_peak_bytes:49},{session_peak_bytes:50.5},
    {session_peak_bytes:Number.MAX_SAFE_INTEGER+1},{startup_library_count:null},{startup_library_count:undefined},
    {startup_library_count:4096},{startup_library_count:-1},{startup_library_count:0.5},{startup_library_count:false},
    {cache_verified:1},{cache_verified:null},{cache_verified:undefined},{cache_peak_bytes:null},
    {cache_peak_bytes:-1},{cache_peak_bytes:0.5},{cache_peak_bytes:Number.MAX_SAFE_INTEGER+1},
    {cache_peak_bytes:0},{cache_peak_bytes:49},{cache_verified:true},{cache_key:signer},{cache_verified:null,cache_peak_bytes:null}])
    assert.equal(shrinkToolMatches({...gguf,quantizer:{...quant,...change}},selected),false)
  const cached = {...quant,cache_verified:true,cache_peak_bytes:0}
  assert.ok(shrinkToolMatches({...gguf,quantizer:cached},selected))
  const release = (change, proof = quant) => {
    const quantizer = {...proof,...change}
    return shrinkToolMatches({...gguf,quantizer},{...selected,target:quantizer.target})
  }
  assert.ok(release({qualification:'mismatch'}))
  for (const target of ['macos-arm64-metal','linux-x64-cpu','linux-arm64-cpu'])
    assert.ok(release({target,qualification:'matched',build:'b123'}))
  for (const target of ['windows-x64-cpu','linux-x64-vulkan']) {
    assert.ok(release({target}))
    assert.equal(release({target,qualification:'mismatch'}),false)
  }
  for (const build of ['b1','b1234','b9999999999']) {
    assert.ok(release({qualification:'matched',build}))
    assert.ok(release({qualification:'matched',build},cached))
    assert.equal(release({qualification:'mismatch',build}),false)
    assert.equal(release({build}),false)
  }
  for (const build of [undefined,null,0,'','b','b0','b01','b12345678901','B1','b123 ','b1.1','b1\n'])
    assert.equal(release({qualification:'matched',build}),false)
  for (const change of [{qualification:null},{qualification:'approved'},{qualification:'__proto__'},
    {build:undefined},{launch_authorized:true},{qualification:'matched',build:'b1',target:'windows-x64-cpu'}])
    assert.equal(release(change),false)
  for (const count of [0,4095])
    assert.ok(shrinkToolMatches({...gguf,quantizer:{...quant,startup_library_count:count,session_peak_bytes:50}},selected))
  const unresolved = {...quant,imports_matched:false,startup_code_bytes:null,session_peak_bytes:null,startup_library_count:null}
  assert.ok(shrinkToolMatches({...gguf,quantizer:unresolved},selected))
  assert.equal(release({qualification:'matched',build:'b12'},unresolved),false)
  assert.equal(release({qualification:'mismatch'},unresolved),false)
  for (const change of [{session_peak_bytes:0},{session_peak_bytes:8192},{startup_library_count:0}])
    assert.equal(shrinkToolMatches({...gguf,quantizer:{...unresolved,...change}},selected),false)
  assert.equal(shrinkToolMatches({...gguf,conversion_kit:kit},selected),false)
  assert.equal(shrinkToolMatches({...safe,quantizer:quant},fields),false)
  assert.equal(shrinkToolMatches(gguf,{...selected,context:1024}),false)
  assert.equal(shrinkToolMatches(gguf,{...selected,on:undefined}),false)
  const cuda = {...unresolved,target:'linux-x64-cuda',companion_sha256:signer,
    cache_verified:null,cache_peak_bytes:null}
  assert.ok(shrinkToolMatches({...gguf,quantizer:cuda},{...selected,target:cuda.target}))
  assert.equal(release({qualification:'matched',build:'b12',imports_matched:true},cuda),false)
  assert.equal(release({qualification:'mismatch',imports_matched:true},cuda),false)
  for (const change of [{companion_sha256:null},{cache_verified:false},{cache_peak_bytes:0},
    {session_peak_bytes:50},{startup_library_count:0},
    {cache_verified:true,cache_peak_bytes:0},{cache_verified:false,cache_peak_bytes:4096}])
    assert.equal(shrinkToolMatches({...gguf,quantizer:{...cuda,...change}},{...selected,target:cuda.target}),false)
})

test('conversion storage binds a complete signed kit to one runtime release, signer and platform', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const target = 'aarch64-apple-darwin', version = 'v1.2.3', signer = 'b'.repeat(64)
  const fields = {drive,version,signer,target}
  const input = {action:'add_conversion', version, signer, target}
  const names = ['conversion.json','conversion.json.sig','payload/LICENSE','payload/convert_hf_to_gguf.py',
    'payload/python.LICENSE','payload/python.tar.gz','payload/test_pkg-1.0.0-py3-none-any.whl','payload/test_pkg.LICENSE']
  const files = names.map(path => ({path,size:88,sha256:'c'.repeat(64)}))
  const plan = {input,version:1,vault_id:drive,caller:'desktop',effect:'costly',offline:true,
    network:false,execution:false,permanent:false,disclosure:false,trust_change:true,
    destination:'VAULT/engines/convert-kit/'+version+'/'+target, download_bytes:0,
    copy_bytes:files.length*88,peak_bytes:4096,free_bytes:5000,files,
    plan_id:'0193a000-2222-7000-8000-1111ccdd1234',plan_hash:'d'.repeat(64),
    created_at:1800000000,expires_at:1800001800}
  const valid = changes => conversionMatches({...plan,...changes},fields)
  assert.ok(valid({}))
  for (const change of [{offline:false},{network:true},{execution:true},{disclosure:true},{permanent:true},
    {trust_change:false},{download_bytes:1},{copy_bytes:1},{free_bytes:1},{peak_bytes:0},{files:[]},
    {caller:'cli'},{effect:'change'},{destination:'elsewhere'},{vault_id:plan.plan_id},{remote:{}},
    {plan_hash:'bad'},{plan_id:'bad'},{expires_at:0},{engine_damage:[]},{deletions:[{}]}])
    assert.equal(valid(change), false)
  for (const change of [{action:'add_engine'},{target:'macos-arm64-metal'},{version:'v1.2.4'},
    {signer:'f'.repeat(64)},{folder:'/private'}]) assert.equal(valid({input:{...input,...change}}),false)
  for (const change of [{drive:plan.plan_id},{signer:'other'},{target:'x86_64-apple-darwin'},{version:'v2.0.0'}])
    assert.equal(conversionMatches(plan,{...fields,...change}),false)
  for (const change of [{path:'payload/other.LICENSE'},{path:'payload/../test_pkg.LICENSE'},
    {path:'payload/LICENSE'},{path:'payload/unknown'},{sha256:'bad'},{size:-1}])
    assert.equal(valid({files:[...files.slice(0,-1),{...files.at(-1),...change}]}),false)
  for (const index of [0,1,2,3,4,5,6,7])
    assert.equal(valid({files:files.filter((_,i) => i !== index),copy_bytes:7*88}),false)
})

test('runtime selection includes required companions and excludes standalone CUDA libraries', () => {
  assert.equal(installTargets('standard').length,5)
  assert.equal(installTargets('extended').length,17)
  assert.deepEqual(installTargets('macos-arm64-metal'),['macos-arm64-metal'])
  for (const prefix of ['linux-x64','linux-arm64','windows-x64','windows-arm64']) {
    const target = prefix+'-cuda'
    assert.deepEqual(installTargets(target),[target,target+'rt'])
    assert.deepEqual(installTargets(target+'rt'),[])
  }
  assert.deepEqual(installTargets('other'),[])
})

test('offline installation ties review to signer, selection, version, archive set, incremental cost and vault', () => {
  const version = 'v1.2.3', signer = 'a'.repeat(64), drive = '0193a000-1111-7000-8000-1111ccdd1234', selection = 'macos-arm64-metal'
  const selected = {version, signer, drive, selection}
  const file = (path) => ({path, size:321, sha256:'c'.repeat(64)})
  const source = file('source.tar.gz'), archive = file('macos-arm64-metal/llama-v1.2.3-bin-macos-arm64.tar.gz')
  const input = {action:'add_engine',version,all:false,target:selection,signer,commit:'d'.repeat(40),
    staging:'.version-'+'b'.repeat(64)+'.ready', reuse_staged:false, missing_digests:['source.tar.gz']}
  const plan = {input,vault_id:drive,offline:true,caller:'desktop',network:false,execution:false,permanent:false,
    trust_change:true,disclosure:false,effect:'costly',destination:'VAULT/engines/llama.cpp/'+version,
    version:1,plan_id:drive.replace('1234','abcd'),plan_hash:'f'.repeat(64),created_at:1000,expires_at:2800,
    copy_bytes:1200,peak_bytes:8192,free_bytes:2**31+8192,download_bytes:0,files:[source,archive]}
  assert.ok(installMatches(plan,selected))
  assert.ok(installMatches({...plan,copy_bytes:0,input:{...input,reuse_staged:true}},selected))
  for (const changes of [{offline:false},{network:true},{execution:true},{permanent:true},{trust_change:false},
    {disclosure:true},{effect:'change'},{vault_id:'other'},{caller:'cli'},{destination:'elsewhere'},
    {plan_id:drive},{plan_hash:'bad'},{expires_at:3000},{peak_bytes:100},{free_bytes:2**31+8191},
    {peak_bytes:Number.MAX_SAFE_INTEGER+1},{free_bytes:null},{copy_bytes:1},{deletions:[]},
    {download_bytes:1},{copy_bytes:0},{files:[source]},{files:[source,source]},{files:[source,archive,archive]},
    {files:[source,{...archive,sha256:''}]},{files:[source,file('macos-arm64-metal/../other')]}])
    assert.ok(!installMatches({...plan,...changes},selected))
  for (const changes of [{action:'copy'},{version:'v1.2.4'},{target:'linux-x64-cpu'},{signer:'e'.repeat(64)},
    {all:true},{staging:'other'},{commit:'main'},{missing_digests:['unrelated']},{reuse_staged:true}])
    assert.ok(!installMatches({...plan,input:{...input,...changes}},selected))
  assert.ok(!installMatches({...plan,copy_bytes:0,peak_bytes:0,input:{...input,reuse_staged:true}},selected))
})

import { engineRepairState, engineExportMatches } from '../desktop/engine-repair.mjs'

test('runtime evidence export binds one offline record to the selected drive, signer and external folder', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const version = 'v1.2.3', signer = 'b'.repeat(64), folder = '/external/Recovery records'
  const selection = {drive, version, signer, folder}
  const file = {path:'llama-v1.2.3-recovery.json', size:1528, sha256:'c'.repeat(64)}
  const to = folder + '/' + file.path
  const input = {action:'export_engine_recovery', version, signer, to}
  const p = {version:1, caller:'desktop', input, vault_id:drive, destination:to,
    plan_id:'0193a000-2222-7000-8000-1111ccdd1234', plan_hash:'a'.repeat(64),
    created_at:1800000000, expires_at:1800001800, effect:'change', offline:true, network:false,
    disclosure:true, trust_change:false, permanent:false, execution:false, download_bytes:0,
    files:[file], copy_bytes:file.size, peak_bytes:4096, free_bytes:9999999}
  const valid = (changes, selected = selection) => engineExportMatches({...p, ...changes}, selected)
  assert.ok(valid({}))
  const root = '/' + file.path
  assert.ok(valid({destination:root, input:{...input,to:root}}, {...selection,folder:'/'}))
  for (const change of [{version:2},{caller:'cli'},{vault_id:p.plan_id},{destination:'/other'},
    {effect:'costly'},{offline:false},{network:true},{execution:true},{trust_change:true},
    {disclosure:false},{permanent:true},{copy_bytes:0},{download_bytes:1},{peak_bytes:1},
    {free_bytes:4095},{files:[]},{files:[file,file]},{plan_hash:'bad'},{plan_id:'malformed'},
    {expires_at:p.created_at},{remote:{}},{deletions:[]},{engine_damage:[]},{input:null}])
    assert.equal(valid(change), false)
  for (const change of [{action:'repair_engine'},{version:'v1.2.4'},{signer:'f'.repeat(64)},
    {to:root},{recovery_sha256:file.sha256}])
    assert.equal(valid({input:{...input,...change}}), false)
  for (const change of [{sha256:'A'.repeat(64)},{path:'../'+file.path},{path:'other'},{size:0},
    {size:1.5},{size:16385}])
    assert.equal(valid({files:[{...file,...change}],copy_bytes:change.size ?? file.size,peak_bytes:32768}), false)
  for (const change of [{drive:p.plan_id},{signer:'bad'},{folder:'/other'},{version:'v1.2.4'}])
    assert.equal(valid({}, {...selection,...change}), false)
})

test('local engine repair requires the exact signer, drive and complete recoverable components', () => {
  const version = 'v1.2.3', signer = 'a'.repeat(64), drive = 'vault'
  const selected = {drive, version, signer, directories:['linux-x64-cpu']}
  const source = {target:'source', manifest_sha256:'c'.repeat(64), intact:true, repairable:true,
    valid_indexes:[true,true], damaged_blocks:0, damaged_recovery:0, differing_files:0, deficit:0,
    lengths_changed:0, long_files:0, sums_match:true, recovery_length_changed:false}
  const cpu = {...source,target:'linux-x64-cpu'}
  const input = {action:'repair_engine', version, signer}
  const plan = {input,vault_id:drive,offline:true,caller:'desktop',network:false,execution:false,permanent:false,
    trust_change:false,disclosure:false,effect:'costly',destination:'VAULT/engines/llama.cpp/'+version,
    copy_bytes:0,download_bytes:0,peak_bytes:0,free_bytes:5000,engine_damage:[source,cpu]}
  const state = (change) => engineRepairState({...plan,...change},selected)
  assert.equal(state({}),'clean')
  const damaged = {...cpu, intact:false, damaged_blocks:1}
  assert.equal(state({engine_damage:[damaged,source]}),'repair')
  assert.equal(state({engine_damage:[source,{...damaged,repairable:false,deficit:1}]}),'blocked')
  for (const change of [{network:true},{execution:true},{offline:false},{trust_change:true},{permanent:true},
    {caller:'cli'},{download_bytes:1},{destination:'other'},{vault_id:'else'},{input:{...input,signer:'d'.repeat(64)}},
    {input:{...input,recovery_sha256:'e'.repeat(64)}},{input:{...input,version:'v1.2.4'}},
    {engine_damage:[source]},{engine_damage:[cpu,cpu]},{engine_damage:[source,cpu,cpu]}])
    assert.equal(state(change),null)
  for (const change of [{long_files:1},{manifest_sha256:''},{valid_indexes:[1,true]},{deficit:1},
    {damaged_recovery:-1},{intact:true},{target:'linux-arm64-cpu'}])
    assert.equal(state({engine_damage:[source,{...damaged,...change}]}),null)
})

test('external runtime repair requires an independent digest and cannot substitute a local review', () => {
  const version = 'v1.2.3', signer = 'a'.repeat(64), digest = 'b'.repeat(64)
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const local = {drive,version,signer,directories:['macos-arm64-metal']}
  const external = {...local,digest}
  const source = {target:'source',manifest_sha256:'c'.repeat(64),intact:true,repairable:true,
    valid_indexes:[true,true],damaged_blocks:0,damaged_recovery:0,differing_files:0,deficit:0,
    lengths_changed:0,long_files:0,sums_match:true,recovery_length_changed:false}
  const damaged = {...source,target:local.directories[0],intact:false,damaged_blocks:1}
  const input = {action:'repair_engine',version,signer,recovery_sha256:digest}
  const plan = {input,vault_id:drive,offline:true,caller:'desktop',network:false,execution:false,
    version:1,plan_id:'0193a000-2222-7000-8000-1111ccdd1234',plan_hash:'e'.repeat(64),
    created_at:1800000000,expires_at:1800001800,
    permanent:false,trust_change:true,disclosure:false,effect:'costly',destination:'VAULT/engines/llama.cpp/'+version,
    copy_bytes:0,download_bytes:0,peak_bytes:4096,free_bytes:5000,files:[],engine_damage:[damaged,source]}
  const state = (changes, fields = external) => engineRepairState({...plan,...changes},fields)
  assert.equal(state({}),'repair')
  assert.equal(state({engine_damage:[{...source,target:damaged.target},source]}),'clean')
  assert.equal(state({engine_damage:[{...damaged,repairable:false,deficit:1},source]}),'blocked')
  assert.equal(state({},local),null)
  const localPlan = {trust_change:false,input:{action:'repair_engine',version,signer}}
  assert.equal(state(localPlan,local),'repair')
  assert.equal(state(localPlan),null)
  for (const bad of [null,'',digest.toUpperCase(),digest.slice(1),digest+'0',42])
    assert.equal(state({input:{...input,recovery_sha256:bad}},{...external,digest:bad}),null)
  for (const change of [{digest:signer},{signer:digest},{drive:'other'},{version:'v1.2.4'},{directories:[]}])
    assert.equal(state({}, {...external,...change}),null)
  for (const change of [{input:localPlan.input},{trust_change:false},{network:true},{execution:true},
    {disclosure:true},{files:[{}]},{adoption:{}},{deletions:[]},{engine_damage:[source]},
    {plan_hash:'bad'},{plan_id:'bad'},{expires_at:0},{version:2},
    {input:{...input,recovery_sha256:signer}},{input:{...input,file:'/private/record.json'}}])
    assert.equal(state(change),null)
})

import {engineRemovalMatches} from '../desktop/engine-remove.mjs'

test('runtime removal requires a bound permanent review and fresh, explicit retention choice', () => {
  const version = 'v1.2.3', signer = 'a'.repeat(64), drive = 'drive'
  const selected = {version, signer, drive, release:false, pending:false}
  const input = {action:'remove_engine', version, signer, release_retention:false}
  const file = path => ({path, size:123, sha256:'b'.repeat(64)})
  const files = ['source.json','source.json.sig','source.tar.gz','linux-x64-cpu/engine.json',
    'linux-x64-cpu/engine.json.sig','linux-x64-cpu/payload/bin/llama-server'].map(file)
  const plan = {caller:'desktop', offline:true, network:false, disclosure:false, trust_change:false,
    permanent:true, execution:false, effect:'permanent', download_bytes:0, copy_bytes:0, peak_bytes:0,
    vault_id:drive, destination:'VAULT/engines/llama.cpp/'+version, input, files, expires_at:1900000000,
    plan_hash:'c'.repeat(64),plan_id:'00000000-0000-7000-a000-000000000001'}
  assert.ok(engineRemovalMatches(plan,selected))
  const kits = ['aarch64-apple-darwin','aarch64-unknown-linux-musl','x86_64-apple-darwin',
    'x86_64-pc-windows-msvc','x86_64-unknown-linux-musl']
  const bound = {...plan,dependent_kits:kits}
  assert.ok(engineRemovalMatches(bound,{...selected,hasKit:false}))
  for (const target of kits)
    assert.ok(engineRemovalMatches({...plan,dependent_kits:[target]},selected))
  for (const dependent_kits of [null,undefined,[],false,kits[0],{},[null],[[kits[0]]],
    [kits[1],kits[0]],[kits[0],kits[0]],kits.concat(kits[4]),['linux-x64-cpu'],
    ['aarch64-pc-windows-msvc'],['x86_64-unknown-linux-gnu'],[kits[0]+'/..'],[kits[1]+'\n']])
    assert.equal(engineRemovalMatches({...plan,dependent_kits},selected),false)
  assert.equal(engineRemovalMatches({...bound,files:[...files,file('../conversion')]},selected),false)
  for (const change of [{caller:'cli'},{offline:false},{network:true},{execution:true},{trust_change:true},
    {permanent:false},{disclosure:true},{effect:'costly'},{vault_id:'other'},{destination:'elsewhere'},
    {download_bytes:1},{files:[]},{files:files.slice(1)},{files:[...files,files[0]]},{deletions:[{}]},
    {files:[...files,file('a/../b')]},{files:[...files,file('/etc')]},{files:[...files,file('a\\b')]},
    {files:[...files,{...file('a'),size:-1}]},{files:[...files,{...file('b'),sha256:''}]}])
    assert.equal(engineRemovalMatches({...plan,...change},selected),false)
  for (const change of [{action:'repair_engine'},{version:'v1.2.4'},{signer:'f'.repeat(64)},{release_retention:true}])
    assert.equal(engineRemovalMatches({...plan,input:{...input,...change}},selected),false)
  const released = {...plan,input:{...input,release_retention:true}}
  assert.ok(engineRemovalMatches(released,{...selected,release:true}))
  const pending = {...selected,pending:true}
  const staged = {...plan, destination:'VAULT/.reliquary/staging/remove-engine-00000000-0000-7000-a000-000000000002'}
  assert.equal(engineRemovalMatches(staged,selected),false)
  assert.equal(engineRemovalMatches(plan,pending),false)
  assert.ok(engineRemovalMatches({...staged,files:[files[0]]},pending))
  assert.ok(engineRemovalMatches({...staged,files:[]},pending))
  assert.ok(engineRemovalMatches({...staged,files:[],dependent_kits:kits},pending))
  assert.equal(engineRemovalMatches({...staged,destination:staged.destination+'/extra'},pending),false)
})

import {engineCacheMatches,runCachePlanMatches} from '../desktop/engine-cache.mjs'
import {runCacheSelection,runCacheRefreshMatches,runCacheRecheckFields} from '../desktop/run-check.mjs'

test('readiness reviews one missing private copy and rechecks the same pinned model without authorizing it', () => {
  const model = '0193a000-1111-7000-8000-2222ccdd1234', drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const version = 'v1.9.0', target = 'macos-arm64-metal', signer = 'a'.repeat(64), key = 'ed25519:'+'A'.repeat(43)+'='
  const manifest = 'b'.repeat(64), server = 'c'.repeat(64), changed = 'd'.repeat(64)
  const fields = {model,drive,version,signer,key,context:512}, selected = {id:model,confirmed:true}
  const inputs = {context:512,weight_files:2,weight_bytes:490,inputs_sha256:'e'.repeat(64),template_sha256:signer}
  const runtime = {version,target,signer,pinned:true,commit:'e'.repeat(40),manifest_sha256:manifest,
    source_manifest_sha256:signer,server_sha256:server,cache_verified:false,cache_copy_bytes:30,
    cache_peak_bytes:4096,cache_space_sufficient:true,session_peak_bytes:1024,local_space_sufficient:true,
    code_bytes:10,library_count:1,required_library_count:1,generated_text:false,launch_authorized:false,
    loader_verified:false,qualification:'unqualified',capabilities:{chat:false,comparison:false,codex:false,claude_code:false}}
  const report = {model_id:model,status:'runtime_checks_pending',execution:false,history:false,inputs,runtime}
  const result = {vault_id:drive,report}
  const select = (change={},f=fields,m=selected) => runCacheSelection({...result,report:{...report,
    runtime:{...runtime,...change}}},f,m)
  const bound = select()
  assert.equal(bound.manifest,manifest)
  assert.deepEqual(select({pinned:false},{...fields,version:undefined}),bound)
  for(const target of ['linux-x64-cpu','linux-arm64-cpu']) assert.equal(select({target}).target,target)
  for(const change of [{qualification:'mismatch'},{target:'macos-x64-metal'},{cache_space_sufficient:false},
    {cache_verified:true,cache_copy_bytes:0,cache_peak_bytes:0},{version:'v1.10.0'},{server_sha256:'bad'}])
    assert.equal(select(change),null)
  assert.equal(select({},fields,{...selected,confirmed:false}),null)
  assert.equal(select({},{...fields,key:'other'}),null)
  const now = 1700000000
  const plan = {caller:'desktop',vault_id:drive,input:{action:'cache_engine',signer,version,target,clear:false,initialize:false},
    execution:false,network:false,offline:true,trust_change:false,disclosure:false,permanent:false,effect:'costly',
    destination:'RELIQUARY_HOME/engine-cache-'+changed,copy_bytes:30,download_bytes:0,peak_bytes:4096,
    free_bytes:2**31+4096,plan_id:'0193a000-1111-7000-8000-3333ccdd1234',plan_hash:changed,
    created_at:now,expires_at:now+1800,files:['engine.json','engine.json.sig','payload/bin/llama-server']
      .map((path,i)=>({path,sha256:[manifest,changed,server][i],size:10}))}
  const match = (extra={},sign=signer,time=now)=>runCachePlanMatches({plan:{...plan,...extra},signer:sign},bound,time)
  assert.ok(match())
  assert.ok(!match({},changed) && !match({},signer,now+1800))
  for(const change of [{vault_id:model},{input:{...plan.input,clear:true}},{input:{...plan.input,version:'v1.10.0'}},
    {peak_bytes:4097},{copy_bytes:0,peak_bytes:0},{free_bytes:2**31+4095},{created_at:now+1},
    ...[0,2].map(index=>({files:plan.files.map((f,i)=>index===i?{...f,sha256:changed}:f)}))])
    assert.equal(match(change),false)
  const copied = {...runtime,cache_verified:true,cache_copy_bytes:0,cache_peak_bytes:0}
  const fresh = (changes={},extra={}) => ({signer,check:{vault_id:drive,report:{...report,runtime:{...copied,...changes},...extra}}})
  assert.ok(runCacheRefreshMatches({signer,check:result},bound,false))
  assert.ok(!runCacheRefreshMatches({signer,check:result},bound,true))
  assert.ok(!runCacheRefreshMatches(fresh(),bound,false))
  assert.ok(runCacheRefreshMatches(fresh(),bound,true))
  const provider = {engine:'lmstudio',mode:'connected'}
  const recheck = runCacheRecheckFields(bound,{...fields,context:undefined,version:undefined,
    provider,confirmation:'never',index:'4'})
  assert.deepEqual(recheck,{...fields,provider})
  const single = {...inputs,weight_files:1}
  assert.deepEqual(providerFromReadiness(fresh({},{inputs:single}).check,recheck,selected),
    {drive,model,...single,...provider})
  for(const change of [{model:drive},{context:8192},{signer:changed},{version:'v1.10.0'},
    {provider:{...provider,index:'4'}}])
    assert.equal(runCacheRecheckFields(bound,{...fields,...change}),null)
  for(const change of [{manifest_sha256:changed},{server_sha256:changed},{source_manifest_sha256:changed},
    {qualification:'matched'},{pinned:false},{signer:changed},{version:'v1.10.0'},{target:'linux-x64-cpu'}])
    assert.equal(runCacheRefreshMatches(fresh(change),bound,true),false)
  for(const change of [{model_id:drive},{inputs:{...inputs,context:256}},{inputs:{...inputs,inputs_sha256:changed}}])
    assert.equal(runCacheRefreshMatches(fresh({},change),bound,true),false)
  assert.equal(diagnosticFields(fresh().check,fields),null)
  assert.equal(vaultChatFields(fresh().check,fields,true),null)
})

test('private cache review binds the original, target, signer, action and destination', () => {
  const signer = 'a'.repeat(64), version = 'v1.2.3', drive = 'vault', target = 'macos-arm64-metal'
  const fields = {drive,version,signer,target,mode:'copy'}
  const input = {action:'cache_engine',version,signer,target,initialize:false,clear:false}
  const paths = ['engine.json','engine.json.sig','payload/bin/llama-server']
  const files = paths.map(path => ({path,sha256:'b'.repeat(64),size:10}))
  const p = {input,files,vault_id:drive,caller:'desktop',effect:'costly',offline:true,
    network:false,execution:false,permanent:false,trust_change:false,disclosure:false,
    copy_bytes:30,download_bytes:0,peak_bytes:40,free_bytes:1024,expires_at:1900000000,
    plan_id:'00000000-0000-7000-a000-000000000001',plan_hash:'c'.repeat(64),
    destination:'RELIQUARY_HOME/engine-cache-'+'d'.repeat(64)}
  assert.ok(engineCacheMatches(p,fields))
  const reuse = {...p,copy_bytes:0,peak_bytes:0}
  assert.ok(engineCacheMatches(reuse,fields))
  for (const change of [{caller:'cli'},{vault_id:'other'},{offline:false},{execution:true},
    {permanent:true},{network:true},{trust_change:true},{disclosure:true},{effect:'permanent'},
    {copy_bytes:20},{copy_bytes:0},{download_bytes:1},{peak_bytes:29},{destination:p.destination+'/other'},
    {files:[]},{files:[...files,files[0]]},{files:files.slice(1)},{files:files.slice(0,2)},
    {files:files.map(f=>({...f,path:'payload/../bad'}))},{deletions:[{}]}])
    assert.equal(engineCacheMatches({...p,...change},fields),false)
  for (const change of [{initialize:true},{action:'remove_engine'},{clear:true},{finish_removal:true},
    {target:'linux-x64-cpu'},{signer:'b'.repeat(64)},{version:'v1.2.4'}])
    assert.equal(engineCacheMatches({...p,input:{...input,...change}},fields),false)
  const clear = {...reuse,effect:'permanent',permanent:true,input:{...input,clear:true}}
  const remove = {...fields,mode:'clear'}
  assert.ok(engineCacheMatches(clear,remove))
  assert.equal(engineCacheMatches({...clear,files:[]},remove),false)
  assert.equal(engineCacheMatches(clear,fields),false)
  const finish = {...clear,input:{...clear.input,finish_removal:true},
    destination:'RELIQUARY_HOME/.removing-engine-cache-'+'d'.repeat(64)}
  const pending = {...fields,mode:'finish'}
  assert.ok(engineCacheMatches({...finish,files:files.slice(1)},pending))
  assert.ok(engineCacheMatches({...finish,files:[]},pending))
  assert.equal(engineCacheMatches(finish,remove),false)
  assert.equal(engineCacheMatches({...finish,destination:clear.destination},pending),false)
  assert.equal(engineCacheMatches({...finish,files:[{...files[0],path:'other'}]},pending),false)
})

import {ollamaContinuationMatches, providerLoadedMatches, providerMatches, runMatches} from '../desktop/run-check.mjs'
import {canImportOllama, lmstudioFolderFields, ollamaCopyLookup, ollamaImportMatches, ollamaImportFailureKey, providerObservedContext, providerLoadOffer, ollamaReceiptMatches} from '../desktop/provider-check.mjs'
import {ollamaRecoveryFields, ollamaRecoveryMatches} from '../desktop/provider-check.mjs'
import {askEstimatePageMatches, askPreviewMatches, canChatOllama, lmstudioAskMatches, ollamaAskMatches, ollamaAskPhrase, ollamaAskValid, ollamaEndMatches, ollamaMemoryMatches, ollamaMemoryPhrase, ollamaPromptValid,
  ollamaSessionMatches, ollamaStream, chatHistoryLimit, vaultPromptValid, vaultSessionMatches, retireVaultChat, retireProviderSession,
  lmstudioRecheckFields, ollamaRecheckContext, providerInterruptConfirmed, providerActionRecovery} from '../desktop/ollama-chat.mjs'

test('cached Ask pages bind one inquiry, provider and offset to unexpired signed estimates', () => {
  const drive = evidenceVault, model = drive.replace('1234','aaaa'), id = drive.replace('1234','bbbb')
  const plan_id = drive.replace('1234','cccc'), now = 1700000000000
  const row = {repo:'synthetic/input',revision:'1'.repeat(40),expires_at:now/1000+1,
    plan_id,download_bytes:0,scope:'estimate:'+plan_id+':'+evidenceDigest}
  for (const engine of ['ollama','lmstudio']) {
    const fields = {id,drive,model,engine,offset:'32'}
    const page = {...fields,offset:32,next_offset:64,estimates:[row]}
    assert.ok(askEstimatePageMatches(page,fields,now))
    assert.ok(askEstimatePageMatches({...page,next_offset:null,estimates:[]},fields,now))
    assert.ok(!askEstimatePageMatches(page,fields,now+1000))
    for (const offset of ['032',32,'16','-32',null])
      assert.ok(!askEstimatePageMatches(page,{...fields,offset},now))
    for (const patch of [{id:model},{model:drive},{drive:id},{engine:'other'},{offset:'32'},
      {offset:0},{next_offset:32},{next_offset:96},{next_offset:'64'},{extra:true},
      {estimates:null},{estimates:[row,row]},{estimates:Array(33).fill(row)}])
      assert.ok(!askEstimatePageMatches({...page,...patch},fields,now))
    for (const patch of [{repo:'../repo'},{repo:'a/b/c'},{repo:'a/b\n'},{revision:'main'},
      {plan_id:drive},{download_bytes:-1},{download_bytes:'123'},{download_bytes:2**53},
      {expires_at:null},{expires_at:now/1000},{scope:row.scope.replace(plan_id,id)},{token:'secret'}])
      assert.ok(!askEstimatePageMatches({...page,estimates:[{...row,...patch}]},fields,now))
  }
})

test('one cached estimate permits only plan_save, never included in inventory', () => {
  const drive = evidenceVault, model = drive.replace('1234','aaaa'), id = drive.replace('1234','bbbb')
  const plan = drive.replace('1234','cccc'), scope = 'estimate:'+plan+':'+evidenceDigest
  for (const [engine,address,match] of [['ollama','127.0.0.1:11434',ollamaAskMatches],
    ['lmstudio','127.0.0.1:1234',lmstudioAskMatches]]) {
    const binding = {id,drive,model,engine,scope}
    const fields = {...binding,prompt:'How much space?',context:512}
    const preview = {...binding,actions:['plan_save']}
    assert.equal(ollamaAskPhrase(scope,engine),'ESTIMATE '+address)
    assert.ok(askPreviewMatches(preview,fields))
    for (const invalid of ['estimate',scope+' ',scope.toUpperCase(),scope.replace('-7','-4'),
      scope.slice(0,-1),scope.replace(evidenceDigest,'Z'.repeat(64))]) {
      assert.equal(ollamaAskPhrase(invalid,engine),null)
      assert.ok(!askPreviewMatches({...preview,scope:invalid},{...fields,scope:invalid}))
    }
    for (const actions of [[],['list_models'],['list_drives','plan_save'],['plan_save','plan_save']])
      assert.ok(!askPreviewMatches({...preview,actions},fields))
    const reply = {id,vault_id:drive,model_id:model,context:512,history:false,scope,kind:'answer',
      text:'Estimate checked',inspections:['plan_save'],
      ...(engine === 'ollama' ? {inquiry:{id:id.replace('bbbb','dddd'),address}} : {})}
    assert.ok(match(reply,fields))
    assert.ok(!match({...reply,inspections:['list_models']},fields))
    assert.ok(!match({...reply,scope:'inventory'},{...fields,scope:'inventory'}))
    assert.ok(!match(reply,{...fields,scope:scope.replace(evidenceDigest,'b'.repeat(64))}))
    const summary = {completed_inspections:6,rejected_replies:0,approval_previews:6,blocked_previews:0,
      unresolved:['no_final_reply','approval_required']}
    const limit = {...reply,kind:'limit',text:'',inspections:Array(6).fill('plan_save'),summary}
    assert.ok(match(limit,fields))
    assert.ok(!match({...limit,summary:{...summary,approval_previews:5}},fields))
  }
})

test('first-turn Ask previews bind the exact provider inquiry and stay within the chosen scope', () => {
  const drive = evidenceVault, model = drive.replace('1234','aaaa'), id = drive.replace('1234','bbbb')
  for (const engine of ['ollama','lmstudio']) {
    const binding = {drive, model, id, engine}
    for (const [scope, actions] of [
      ['question', []], ['models', ['list_models']], ['drives', ['list_drives']],
      ['inventory', []], ['inventory', ['list_drives']], ['inventory', ['list_models','list_drives']],
      ['inventory', ['list_models','list_drives','check_fit','plan_check','plan_remove','plan_set','plan_shrink']]
    ]) {
      const fields = {...binding, scope, prompt:'How much free space is available?'}
      const reply = {...binding, scope, actions}
      assert.ok(askPreviewMatches(reply, fields))
      for (const patch of [{id:drive},{drive:model},{model:id},{engine:engine === 'ollama' ? 'lmstudio' : 'ollama'},
        {scope:scope === 'question' ? 'inventory' : 'question'},{prompt:fields.prompt},{confirmation:'ASK'},
        {inquiry:{}},{history:false},{actions:null},{actions:['list_models','list_models']},
        {actions:['apply_plan']},{actions:['plan_save']},{actions:['__proto__']},{actions:[['list_models']]}])
        assert.ok(!askPreviewMatches({...reply,...patch},fields))
      for (const name of Object.keys(reply)) {
        const missing = {...reply}
        delete missing[name]
        assert.ok(!askPreviewMatches(missing,fields))
      }
      for (const prompt of ['', 'two\nlines', 'a'.repeat(2001)])
        assert.ok(!askPreviewMatches(reply,{...fields,prompt}))
      if (scope === 'inventory') continue
      for (const other of [[], ['list_models'], ['list_drives'], ['plan_check']])
        if (other[0] !== actions[0]) assert.ok(!askPreviewMatches({...reply,actions:other},fields))
    }
  }
})

test('private vault chat accepts only fresh offline runtime tickets and bounded prompts', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234', model = drive.replace('1234','aaaa')
  const id = drive.replace('1234','cccc'), next = drive.replace('1234','dddd')
  const fields = {drive,model,context:512,turn:0}
  const reply = {id,engine:'llama.cpp',vault_id:drive,model_id:model,turn:0,context:512,history:false}
  const seen = new Set()
  assert.ok(vaultSessionMatches(reply,fields,seen))
  assert.ok(!ollamaSessionMatches(reply,fields,seen))
  for (const patch of [{engine:'ollama'},{engine:undefined},{id:model},{id:drive},{id:'bad'},
    {history:true},{turn:1},{model_id:drive},{vault_id:model},{context:768},{key:'private'}])
    assert.ok(!vaultSessionMatches({...reply,...patch},fields,seen))
  seen.add(id)
  assert.ok(!vaultSessionMatches({...reply,turn:1},{...fields,turn:1},seen))
  assert.ok(vaultSessionMatches({...reply,id:next,turn:1},{...fields,turn:1},seen))
  assert.ok(!vaultSessionMatches({...reply,id:next,turn:17},{...fields,turn:17},seen))
  for (const text of ['a\nb\tc','🧪'.repeat(2048),'こんにちは']) assert.ok(vaultPromptValid(text))
  for (const text of ['','\t','x\u061c','x\u200f','x\u2028','x\u2029','x\u202e','x\u2066','x\u2069','a\r',
    'a\0','a\u0085','a\ud800','🧪'.repeat(2048)+'!']) assert.ok(!vaultPromptValid(text))
})

test('vault shutdown requires a positive receipt and interrupt never reuses a spent turn', async () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234', model = drive.replace('1234','aaaa')
  const id = drive.replace('1234','cccc')
  const fields = {drive,model,key:'private',prompt:'private',confirmation:'private'}
  const end = {op:'vaultend',drive,model,id}, cancel = {op:'cancel'}
  const sent = []
  assert.ok(await retireVaultChat(async m => { sent.push(m); return {result:true} },fields,id))
  assert.deepEqual(sent,[end])
  for (const bad of [null,{result:false},{result:1},{result:true,error:'bad'},{}]) {
    sent.length = 0
    assert.ok(!await retireVaultChat(async m => { sent.push(m); return bad },fields,id))
    assert.deepEqual(sent,[end,cancel])
  }
  sent.length = 0
  assert.ok(!await retireVaultChat(async m => { sent.push(m); throw Error() },fields,id))
  assert.deepEqual(sent,[end,cancel])
  sent.length = 0
  assert.ok(!await retireVaultChat(async m => { sent.push(m); return {result:true} },fields,null))
  assert.deepEqual(sent,[cancel])
})

test('provider shutdown sends one cancel and requires an exact null acknowledgement', async () => {
  assert.equal(providerInterruptConfirmed({result:true}),true)
  for(const reply of [null,undefined,{result:null},{result:false},{result:1},{result:'true'},
    {error:'CHECK_INCOMPLETE'},{result:true,error:'CHECK_INCOMPLETE'},{result:true,extra:true}])
    assert.equal(providerInterruptConfirmed(reply),false)
  async function check(reply, expected) {
    const sent = []
    const result = await retireProviderSession(message => {
      sent.push(message)
      return reply()
    })
    assert.deepEqual(sent, [{op:'cancel'}])
    assert.equal(result, expected)
  }
  await check(async () => ({result:null}), true)
  for (const bad of [null, undefined, {}, [null], {result:undefined}, {result:false}, {result:true},
    {result:0}, {result:'null'}, {error:'busy'}, {result:null,error:'busy'}, {result:null,extra:null}])
    await check(async () => bad, false)
  await check(() => { throw Error('bridge unavailable') }, false)
  await check(async () => { throw Error('worker disconnected') }, false)
})

test('Ask and memory failure cleanup never replays a prompt, consent or provider action', async () => {
  const cancelled = {error:'CANCELLED'}, lost = {error:'WORKER_STOPPED'}
  const ok = {result:true}, cleared = {result:null}
  async function check(expected, reply, interrupted, ack, cleanup, calls=1) {
    const sent = []
    const state = await providerActionRecovery(async message => {
      sent.push(message)
      if (cleanup instanceof Error) throw cleanup
      return cleanup
    },reply,interrupted,ack)
    assert.equal(state,expected)
    assert.deepEqual(sent,calls ? [{op:'cancel'}] : [])
  }
  await check('workerStopped',lost,false,undefined,undefined,0)
  await check('workerStopped',cancelled,true,lost,undefined,0)
  await check('workerStopped',cancelled,true,ok,lost)
  await check('interrupted',cancelled,true,ok,cleared)
  await check('failed',cancelled,false,undefined,cleared)
  const expired = {error:'PLAN_EXPIRED'}
  await check('expired',expired,false,undefined,cleared)
  await check('workerStopped',expired,false,undefined,lost)
  await check('uncertain',expired,false,undefined,{result:true})
  await check('uncertain',expired,true,null,cleared)
  await check('interrupted',expired,true,ok,cleared)
  for (const bad of [{...expired,result:null},{...expired,inquiry:{}},{error:'PLAN_EXPIRED '},
    {error:'PLAN_CHANGED'},{result:expired}]) await check('failed',bad,false,undefined,cleared)
  // A late success or malformed response cannot become a renewed grant.
  for (const reply of [null,undefined,{result:{inquiry:'private'}},{error:'CANCELLED',result:{}},
    {error:'private question'}]) await check('failed',reply,true,ok,cleared)
  for (const ack of [null,undefined,{result:false},{error:'FAILED'},{result:true,extra:1}])
    await check('uncertain',cancelled,true,ack,cleared)
  for (const cleanup of [null,undefined,new Error('disconnected'),{result:true},{result:null,error:'FAILED'}])
    await check('uncertain',cancelled,true,ok,cleanup)
})

test('interrupted imports never inherit download resume advice', () => {
  assert.equal(ollamaImportFailureKey('CANCELLED'),'ollamaImportInterrupted')
  assert.equal(ollamaImportFailureKey('WORKER_STOPPED'),'WORKER_STOPPED')
  for (const error of ['CHECK_INCOMPLETE','PLAN_CHANGED',undefined,null,'user content'])
    assert.equal(ollamaImportFailureKey(error),'ollamaImportUncertain')
})

test('interrupted imports offer only an explicit local check of the same attempt', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234', model = '0193a000-1111-7000-8000-2222ccdd1234'
  const attempt = '0193a000-1111-7000-8000-3333ccdd1234'
  const fields = {drive, model, attempt}
  const plan = {vault_id:drive, plan_id:attempt, input:{action:'import_ollama', model, context:512},
    destination:'127.0.0.1:11434/reliquary/'+attempt, plan_hash:'a'.repeat(64)}
  const failure = {error:'CANCELLED', recoverable:true}
  const request = (reply, reviewed=plan) => ollamaRecoveryFields(reply,reviewed,{drive,model,context:'512'})
  assert.deepEqual(request(failure), fields)
  for (const bad of [undefined, null, {}, {error:'CANCELLED'}, {recoverable:true}, {error:'CHECK_INCOMPLETE'},
    ...[{error:'WORKER_STOPPED'}, {error:1}, {error:' '}, {result:null}, {inquiry:{}}, {recoverable:'true'},
      {recoverable:false}, {continuation:true}].map(change => ({...failure,...change}))])
    assert.equal(request(bad), null)
  for (const change of [{vault_id:model},{plan_id:'x'},{input:{...plan.input,model:drive}},
    {input:{...plan.input,action:'save'}},{destination:'another tag'}])
    assert.equal(request(failure,{...plan,...change}),null)
  const result = {...fields,matched:true}
  assert.ok(ollamaRecoveryMatches(result,fields))
  for (const bad of [undefined,null,false,true,{}, ...[{drive:model},{model:drive},{attempt:drive},
    {matched:false},{matched:1},{inquiry:{}},{error:'CANCELLED'},{continuation:true}]
    .map(change=>({...result,...change}))]) assert.ok(!ollamaRecoveryMatches(bad,fields))
})

test('only a confirmed Ollama stop can prefill a fresh local comparison for the same model', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234', model = '0193a000-1111-7000-8000-2222ccdd1234'
  const original = {drive,model,context:512,confirmation:'never',index:'4',prompt:'private'}
  const stopped = {drive,model,cleared:true,stopped:true,acknowledged:true,offline:false}
  assert.equal(ollamaRecheckContext(original,stopped),512)
  for (const change of [{cleared:false},{cleared:null},{acknowledged:false},{acknowledged:undefined},{stopped:false},{offline:true},
    {drive:model},{model:drive},{model:undefined}])
    assert.equal(ollamaRecheckContext(original,{...stopped,...change}),null)
  for (const context of [0,'512',4294967296,1.25,null])
    assert.equal(ollamaRecheckContext({...original,context},stopped),null)
  assert.equal(ollamaRecheckContext({...original,model:drive},{...stopped,model:drive}),null)
})

test('a fresh LM Studio comparison keeps placement and verified inputs but discards question, scope and authority', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234', model = '0193a000-1111-7000-8000-2222ccdd1234'
  const inputs = {context:512,weight_files:1,weight_bytes:100,inputs_sha256:'a'.repeat(64),template_sha256:'b'.repeat(64)}
  const untrusted = {index:'0',prompt:'private',confirmation:'secret',folder:'/private',scope:'inventory',id:drive}
  for (const mode of ['connected','copy']) {
    const selection = lmstudioRecheckFields({drive,model,...untrusted},mode,{...inputs,...untrusted})
    assert.deepEqual(selection,{drive,model,engine:'lmstudio',mode,...inputs})
    assert.ok(sameProviderInputs(selection,{drive,model},inputs))
    assert.ok(!sameProviderInputs(selection,{drive,model},{...inputs,inputs_sha256:'c'.repeat(64)}))
  }
  for (const change of [{context:0},{context:4294967296},{weight_files:2},{weight_bytes:0},
      {inputs_sha256:undefined},{template_sha256:'malformed'}])
    assert.equal(lmstudioRecheckFields({drive,model},'copy',{...inputs,...change}),null)
  assert.equal(lmstudioRecheckFields({drive,model:drive},'copy',inputs),null)
  assert.equal(lmstudioRecheckFields({drive,model},'other',inputs),null)
})

test('Ask requires scope-specific approval and a bounded single-line question', () => {
  assert.equal(ollamaAskPhrase('question'), 'ASK 127.0.0.1:11434')
  assert.equal(ollamaAskPhrase('inventory'), 'INVENTORY 127.0.0.1:11434')
  assert.equal(ollamaAskPhrase('question','lmstudio'), 'ASK 127.0.0.1:1234')
  assert.equal(ollamaAskPhrase('inventory','lmstudio'), 'INVENTORY 127.0.0.1:1234')
  for (const scope of ['models','drives']) {
    assert.equal(ollamaAskPhrase(scope), scope.toUpperCase()+' 127.0.0.1:11434')
    assert.equal(ollamaAskPhrase(scope,'lmstudio'), scope.toUpperCase()+' 127.0.0.1:1234')
  }
  assert.equal(ollamaAskPhrase('chat','lmstudio'), null)
  assert.equal(ollamaAskPhrase('question','127.0.0.1:1234'), null)
  for (const invalid of ['chat', 'all', '', null, '__proto__']) assert.equal(ollamaAskPhrase(invalid), null)
  assert.ok(ollamaAskValid('🌗'.repeat(2000)))
  assert.ok(ollamaAskValid('模型é'))
  for (const invalid of ['', null, 1, '  ', '🌗'.repeat(2001), '\ud800', '\udfff'])
    assert.equal(ollamaAskValid(invalid),false)
  for (const code of [0,9,10,13,31,127,159,0x061c,0x200e,0x200f,0x2028,0x2029,0x202e,0x2066,0x2069])
    assert.equal(ollamaAskValid('a'+String.fromCodePoint(code)+'b'),false)
})

test('LM Studio answers consume the single comparison with no followup grant or instance ID', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const fields = {drive:'vault',model:'model',id,context:512,scope:'question'}
  const base = {id,vault_id:'vault',model_id:'model',context:512,history:false,
    kind:'answer',scope:'question',text:'<script>plain text</script>',inspections:[]}
  assert.ok(lmstudioAskMatches(base,fields))
  assert.ok(lmstudioAskMatches({...base,kind:'question'},fields))
  assert.ok(!ollamaAskMatches(base,fields))
  assert.ok(!lmstudioAskMatches(null,fields))
  for (const change of [{history:true},{vault_id:'wrong'},{model_id:'wrong'},{context:128},
    {id:id.replace('1234','abcd')},{instance_id:'private'},{inquiry:null},
    {inquiry:{id:id.replace('1234','abcd'),address:'127.0.0.1:1234'}},{execution:true},
    {kind:'action'},{text:''},{text:'two\nlines'},{scope:'inventory'},{inspections:['list_models']}])
    assert.ok(!lmstudioAskMatches({...base,...change},fields))
  const inventory = {...fields,scope:'inventory'}
  const checked = {...base,scope:'inventory',inspections:['list_drives']}
  assert.ok(lmstudioAskMatches(checked,inventory))
  assert.ok(!lmstudioAskMatches({...checked,inspections:['apply_plan']},inventory))
  const limited = {...checked,kind:'limit',text:'',inspections:Array(6).fill('check_fit'),
    summary:{completed_inspections:6,rejected_replies:0,approval_previews:0,blocked_previews:0,
      unresolved:['no_final_reply']}}
  assert.ok(lmstudioAskMatches(limited,inventory))
  assert.ok(!lmstudioAskMatches({...limited,summary:{...limited.summary,completed_inspections:5}},inventory))
})

test('Ask binds a fresh review to one scope and rejects added capabilities or hidden inspections', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const inquiry = {id:id.replace('1234','abcd'),address:'127.0.0.1:11434'}
  const fields = {drive:'vault',model:'model',id,context:512,scope:'question'}
  const base = {id,vault_id:'vault',model_id:'model',context:512,history:false,inquiry,
    kind:'answer',scope:'question',text:'<script>untrusted text</script>',inspections:[]}
  const valid = (change, request=fields) => ollamaAskMatches({...base,...change},request)
  assert.ok(valid({}))
  assert.ok(valid({kind:'question'}))
  assert.equal(valid({kind:'limit',text:''}),false)
  for (const change of [{history:true},{vault_id:'wrong'},{model_id:'wrong'},{context:513},{id:inquiry.id},
    {inquiry:{...inquiry,id}},{inquiry:{...inquiry,address:'127.0.0.1:1234'}},{inquiry:{...inquiry,token:'x'}},
    {execution:false},{prompt:'secret'},{kind:'limit'},{kind:'action'},{text:''},{text:' '},{text:'a\nb'},
    {text:'\u202e'},{text:'x'.repeat(2001)},{scope:'inventory'},{inspections:['list_models']},{inspections:null}])
    assert.equal(valid(change),false)
  const scope = 'inventory', request = {...fields,scope}
  for (const action of ['list_models','list_drives','check_fit','plan_check','plan_remove','plan_set','plan_shrink'])
    assert.ok(valid({scope,inspections:Array(6).fill(action)},request))
  for (const inspections of [Array(7).fill('check_fit'),['plan_add'],['approve'],['get_log'],['__proto__'],
    ['constructor'],[null],[['list_models']],[{action:'list_drives'}],'list_drives'])
    assert.equal(valid({scope,inspections},request),false)
  assert.equal(valid({scope:'all'},{...fields,scope:'all'}),false)
  assert.equal(ollamaAskMatches(null,fields),false)
})

test('Narrow Ask permissions bind each local service to one list and exclude all previews', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const inquiry = {id:id.replace('1234','abcd'),address:'127.0.0.1:11434'}
  for (const matches of [ollamaAskMatches,lmstudioAskMatches]) {
    for (const scope of ['models','drives']) {
      const fields = {drive:'vault',model:'model',id,context:512,scope}
      const reply = {id,vault_id:'vault',model_id:'model',context:512,history:false,
        scope,kind:'answer',text:'ok',...(matches === ollamaAskMatches ? {inquiry} : {})}
      const allowed = 'list_'+scope
      const valid = (inspections,extra={}) => matches({...reply,inspections,...extra},fields)
      assert.ok(valid([]))
      assert.ok(valid([allowed]))
      assert.ok(valid([allowed],{kind:'question'}))
      assert.ok(!valid([allowed],{scope:'inventory'}))
      assert.ok(!valid(Array(7).fill(allowed)))
      for (const action of ['list_models','list_drives','check_fit','plan_check','plan_remove','plan_set','plan_shrink','approve',null])
        if (action !== allowed) assert.ok(!valid([allowed,action]))
      const summary = {completed_inspections:6,rejected_replies:0,approval_previews:0,blocked_previews:0,
        unresolved:['no_final_reply']}
      const limit = {kind:'limit',text:'',summary}
      const checks = Array(6).fill(allowed)
      assert.ok(valid(checks,limit))
      for (const [count,reason] of [['approval_previews','approval_required'],['blocked_previews','blocked_previews']])
        assert.ok(!valid(checks,{...limit,summary:{...summary,[count]:1,unresolved:['no_final_reply',reason]}}))
    }
  }
})

test('Ask limits account for every step and only display consistent host summaries', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const inquiry = {id:id.replace('1234','abcd'),address:'127.0.0.1:11434'}
  const fields = {drive:'vault',model:'model',id,context:512,scope:'inventory'}
  const summary = {completed_inspections:5,rejected_replies:1,approval_previews:1,blocked_previews:1,
    unresolved:['no_final_reply','approval_required','blocked_previews']}
  const result = {id,inquiry,vault_id:'vault',model_id:'model',history:false,context:512,scope:'inventory',
    kind:'limit',text:'',inspections:['list_drives','list_models','plan_remove','plan_shrink','check_fit'],summary}
  const valid = (patch,change={}) => ollamaAskMatches({...result,summary:{...summary,...patch},...change},fields)
  assert.ok(valid({}))
  assert.ok(valid({rejected_replies:0,completed_inspections:6},{inspections:[...result.inspections,'plan_set']}))
  assert.ok(valid({approval_previews:0,unresolved:['no_final_reply','blocked_previews']}))
  assert.ok(valid({blocked_previews:0,unresolved:['no_final_reply','approval_required']}))
  assert.ok(valid({approval_previews:0,blocked_previews:0,unresolved:['no_final_reply']}))
  const {summary:ignored,...missing} = result
  assert.equal(ollamaAskMatches(missing,fields),false)
  for (const change of [{kind:'question',text:'why?'},{kind:'answer',text:'yes'},{text:'extra'},{summary:null},
    {next:['command']},{inspections:[...result.inspections,'list_models']}]) assert.equal(valid({},change),false)
  assert.equal(valid({completed_inspections:4,rejected_replies:2},{inspections:result.inspections.slice(1)}),false)
  for (const patch of [{completed_inspections:6},{rejected_replies:0},{rejected_replies:true},
    {approval_previews:5},{blocked_previews:-1},{approval_previews:1.5},{approval_previews:'1'},
    {approval_previews:0},{blocked_previews:0},{next:['command']},{unresolved:null},{unresolved:[]},
    {unresolved:['no_final_reply','blocked_previews','approval_required']},
    {unresolved:['no_final_reply','approval_required','approval_required']},
    {unresolved:['no_final_reply','approval_required','run_command']},
    {unresolved:['no_final_reply']},{unresolved:[...summary.unresolved,'untrusted']}])
    assert.equal(valid(patch),false)
})

test('ending a chat consumes its current ticket and issues only a fresh review for memory or another chat', () => {
  const first = '0193a000-1111-7000-8000-1111ccdd1234'
  const id = first.replace('1234','abcd')
  const seen = new Set([first,id])
  const inquiry = {id:first.replace('1234','efab'),address:'127.0.0.1:11434'}
  const fields = {id,drive:'vault',model:'model',context:512}
  const reply = {id,vault_id:fields.drive,model_id:fields.model,context:512,history:false,inquiry}
  assert.ok(ollamaEndMatches(reply,fields,seen))
  for (const key of ['drive','model']) {
    const field=key==='drive'?'vault_id':'model_id'
    assert.ok(!ollamaEndMatches({...reply,[field]:inquiry.id},{...fields,[key]:inquiry.id},seen))
  }
  for (const change of [{id:first},{vault_id:'other'},{model_id:'other'},{context:1024},{history:true},
    {loaded:true},{prompt:'private'},{inquiry:null},{inquiry:{...inquiry,id:first}},{inquiry:{...inquiry,id}},
    {inquiry:{...inquiry,id:'invalid'}},{inquiry:{...inquiry,address:'localhost:11434'}},
    {inquiry:{...inquiry,action:'unload'}}]) assert.ok(!ollamaEndMatches({...reply,...change},fields,seen))
  assert.ok(!ollamaEndMatches(reply,fields,new Set()))
  assert.ok(!ollamaEndMatches(null,fields,seen))
})

test('Ollama memory changes bind the selected action and issue a new review, never a chat', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const inquiry = {id:id.replace('1234','abcd'),address:'127.0.0.1:11434'}
  for (const invalid of [undefined, '', 'LOAD', 'restart']) assert.equal(ollamaMemoryPhrase(invalid), null)
  for (const action of ['load','unload']) {
    const fields = {drive:'vault',model:'model',id,context:512,action}
    const loaded = action === 'load'
    assert.equal(ollamaMemoryPhrase(action), (loaded ? 'LOAD ' : 'UNLOAD ') + inquiry.address)
    const reply = {id, vault_id:fields.drive,model_id:fields.model,context:512,loaded,changed:true,
      history:false,inquiry}
    assert.ok(ollamaMemoryMatches(reply,fields))
    assert.ok(ollamaMemoryMatches({...reply,changed:false},fields))
    assert.ok(!ollamaMemoryMatches(reply,{...fields,action:'other'}))
    for (const change of [{id:inquiry.id},{vault_id:'other'},{model_id:'other'},{context:513},{loaded:!loaded},
      {loaded:1},{changed:'yes'},{history:true},{execution:true},{inquiry:null},{inquiry:{...inquiry,id}},
      {inquiry:{...inquiry,id:'invalid'}},{inquiry:{...inquiry,address:'127.0.0.1:1234'}},
      {inquiry:{...inquiry,chat:true}}]) assert.ok(!ollamaMemoryMatches({...reply,...change},fields))
  }
})

test('Ollama chat requires its own matched review, exact tested build and fresh per-turn ticket', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const inquiry = {id,address:'127.0.0.1:11434'}
  const p = {engine:'ollama',weight_match:true,installation_checked:true,tested_cli_version:'0.35.1',import_approved:false}
  assert.ok(canChatOllama(p,inquiry,false))
  assert.ok(!canChatOllama(p,inquiry,true))
  assert.ok(!canChatOllama(p,null,false))
  assert.ok(!canChatOllama(p,{id,address:'localhost:11434'},false))
  for (const patch of [{engine:'lmstudio'},{weight_match:null},{weight_match:false},{installation_checked:false},
    {tested_cli_version:'0.35.2'},{import_approved:true}])
    assert.ok(!canChatOllama({...p,...patch},inquiry,false))
  const fields = {drive:'drive',model:'model',context:512,turn:1}
  const seen = new Set([id])
  const reply = {id:id.replace('1234','abcd'),vault_id:'drive',model_id:'model',turn:1,context:512,history:false}
  assert.ok(ollamaSessionMatches(reply,fields,seen))
  for (const change of [{id},{id:'other'},{model_id:'other'},{vault_id:'other'},{turn:2},{context:513},
    {history:true},{prompt:'private'}]) assert.ok(!ollamaSessionMatches({...reply,...change},fields,seen))
  assert.ok(!ollamaSessionMatches({...reply,turn:17},{...fields,turn:17},seen))
})

test('Ollama prompts are bounded by UTF-8 bytes and deltas are ordered plain text for one turn', () => {
  assert.ok(ollamaPromptValid('Hi\n\tthere'))
  assert.ok(ollamaPromptValid('🧪'.repeat(2048)))
  for (const text of ['', ' \t\n', 'a\r', 'a\0', 'a\u0085', 'a\ud800', '🧪'.repeat(2048)+'!'])
    assert.ok(!ollamaPromptValid(text))
  let output = ''
  const stream = ollamaStream('request', text => { output += text })
  for (const text of ['<img ', 'src=x>\n', 'test']) assert.ok(stream.accept({id:'request',text}))
  assert.equal(output,'')
  assert.ok(stream.complete())
  assert.ok(stream.publish())
  assert.equal(output,'<img src=x>\ntest')
  assert.ok(!stream.publish())
  assert.ok(!stream.accept({id:'request',text:'trailing'}))
  assert.equal(output,'<img src=x>\ntest')
  const limit = ollamaStream('request', () => {})
  assert.ok(!limit.complete())
  for (let i=0;i<65536;i++) assert.ok(limit.accept({id:'request',text:'x'}))
  assert.ok(!limit.accept({id:'request',text:'x'}))
  assert.ok(!limit.complete())
  assert.ok(!limit.publish())
  const bytes = ollamaStream('request', () => {})
  assert.ok(bytes.accept({id:'request',text:'🧪'.repeat(262144)}))
  assert.ok(!bytes.accept({id:'request',text:'!'}))
  assert.ok(!bytes.publish())
  for (const bad of [{id:'other',text:'stale'}, {id:'request',text:''}, {id:'request',text:1},
    {id:'request',text:'bad',extra:true}, {id:'request',text:'🧪'.repeat(262145)}]) {
    const check = ollamaStream('request', () => assert.fail())
    assert.ok(!check.accept(bad))
    assert.ok(!check.complete())
  }
})

test('unconfirmed, malformed and empty chat turns never publish an assistant fragment', () => {
  for (const chunks of [[], [' \n',' '], ['provisional','bad\ttext'], ['valid',''], ['first','\u202e']]) {
    const stream = ollamaStream('request', () => assert.fail('premature display'))
    for (const text of chunks) stream.accept({id:'request',text})
    assert.equal(stream.publish(), false)
  }
  const stream = ollamaStream('request', () => assert.fail('mixed turn'))
  assert.ok(stream.accept({id:'request',text:'first'}))
  assert.ok(!stream.accept({id:'stale',text:'second'}))
  assert.ok(!stream.publish())
})

test('both chat engines keep completed replies visible at the serialized history limit', () => {
  for (const extra of [0, 1]) {
    let bytes = 2
    const turns = []
    const complete = (prompt, ...chunks) => {
      const stream = ollamaStream('turn', () => {})
      for (const text of chunks) assert.ok(stream.accept({id:'turn', text}))
      assert.ok(stream.complete())
      assert.ok(stream.publish())
      bytes = stream.historyBytes(bytes, prompt)
      turns.push([prompt, chunks.join('')])
      assert.equal(bytes, Buffer.byteLength(JSON.stringify(turns)))
    }
    complete('🧪\t"Hello"\n', 'é\\', '"\n', 'سلام')
    const overhead = Buffer.byteLength(JSON.stringify([...turns, ['Next', '']]))
    complete('Next', 'x'.repeat(524288 - overhead + extra))
    assert.equal(chatHistoryLimit(2, bytes), extra ? 'chatHistoryLimit' : null)
    assert.equal(chatHistoryLimit(16, bytes), 'ollamaLimit')
  }
})

test('both chat engines reject directional controls and fail closed on unsanitized streams', () => {
  const controls = [
    '\0','\b','\v','\r','\x1b','\x1f','\x7f','\x85','\x9f','\ud800','\udfff',
    '\u061c','\u200e','\u200f','\u2028','\u2029','\u202a','\u202b','\u202c','\u202d','\u202e',
    '\u2066','\u2067','\u2068','\u2069',
  ]
  for (const valid of [ollamaPromptValid, vaultPromptValid]) {
    assert.ok(valid('مرحبا\n\tשלום 🧪'))
    for (const control of controls) assert.equal(valid('a'+control+'z'), false)
  }
  for (const control of [...controls, '\t']) {
    const output = []
    const stream = ollamaStream('request', chunk => output.push(chunk))
    for (const text of ['مرحبا','\n','שלום 🧪','\ufffd']) assert.ok(stream.accept({id:'request', text}))
    assert.ok(stream.complete())
    assert.equal(stream.accept({id:'request', text:'before'+control+'after'}), false)
    assert.equal(stream.accept({id:'request', text:'later'}), false)
    assert.equal(stream.complete(), false)
    assert.equal(stream.publish(), false)
    assert.deepEqual(output, [])
  }
})

test('only a tested, local Ollama estimate can offer a separate import', () => {
  const provider = {engine:'ollama',weight_match:null,installation_checked:true,
    tested_cli_version:'0.35.1',import_approved:false,weight_copy_bytes:123,requires_drive:false}
  assert.ok(canImportOllama(provider,false))
  assert.ok(!canImportOllama(provider,true))
  assert.ok(!canImportOllama(provider,undefined))
  assert.ok(!canImportOllama(null,false))
  for (const change of [{engine:'lmstudio'},{lmstudio:null},{lmstudio:{}},{weight_match:false},{weight_match:true},{installation_checked:false},
    {tested_cli_version:'0.35.2'},{import_approved:true},{weight_copy_bytes:0},{requires_drive:true}])
    assert.ok(!canImportOllama({...provider,...change},false))
})

test('Ollama import binds one GGUF, reviewed context, exact CLI, probe, costs, fixed service and unique tag to its receipt', () => {
  const fields = {drive:'vault',model:'model',context:'512',version:'0.35.1',weightBytes:123}
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const input = {action:'import_ollama',model:fields.model,version:fields.version,port:11434,
    store_probe_bytes:32,folder_digest:'a'.repeat(64),context:512}
  const file = {path:'weights.gguf',size:123,sha256:'c'.repeat(64)}
  const plan = {version:1,plan_id:id,plan_hash:'b'.repeat(64),vault_id:fields.drive,caller:'desktop',
    destination:'127.0.0.1:11434/reliquary/'+id,input,files:[file],effect:'costly',permanent:false,
    network:true,disclosure:true,execution:true,offline:false,trust_change:false,
    created_at:1700000000,expires_at:1700001800,download_bytes:0,copy_bytes:123,peak_bytes:2**28,free_bytes:2**32}
  assert.ok(ollamaImportMatches(plan,fields))
  const missing = {...input}
  delete missing.context
  assert.ok(!ollamaImportMatches({...plan,input:missing},fields))
  for (const context of [undefined,null,512,'','0512','1024','512 '])
    assert.ok(!ollamaImportMatches(plan,{...fields,context}))
  for (const context of [1,4294967295])
    assert.ok(ollamaImportMatches({...plan,input:{...input,context}},{...fields,context:String(context)}))
  for (const context of [undefined,null,'512',0,-1,1.5,4294967296])
    assert.ok(!ollamaImportMatches({...plan,input:{...input,context}},{...fields,context:String(context)}))
  for (const change of [{caller:'cli'},{vault_id:'other'},{destination:plan.destination+'x'},
    {destination:plan.destination.replace('11434','1234')},{network:false},{disclosure:false},
    {execution:false},{offline:true},{permanent:true},{trust_change:true},{effect:'read'},
    {plan_id:'other'},{plan_hash:'bad'},{expires_at:0},{copy_bytes:124},{peak_bytes:246},{free_bytes:123},
    {files:[]},{files:[file,file]},{files:[{...file,path:'other.gguf'}]},{files:[{...file,sha256:'bad'}]},
    {remote:{}},{deletions:[{}]}])
    assert.ok(!ollamaImportMatches({...plan,...change},fields))
  for (const change of [{model:'other'},{action:'add'},{port:1234},{version:'0.35.2'},
    {store_probe_bytes:undefined},{store_probe_bytes:64},{folder_digest:'bad'}])
    assert.ok(!ollamaImportMatches({...plan,input:{...input,...change}},fields))
  const receipt = {operation_id:id,vault_id:fields.drive,model_id:fields.model,ollama_tag:'reliquary/'+id}
  assert.ok(ollamaReceiptMatches(receipt,plan))
  assert.ok(ollamaReceiptMatches({...receipt,continuation:true},plan))
  assert.ok(!ollamaReceiptMatches({...receipt,error:'WORKER_STOPPED'},plan))
  assert.ok(!ollamaReceiptMatches({...receipt,continuation:true,model_ids:[fields.model]},plan))
  for (const continuation of [null,false,'true',1,{}])
    assert.ok(!ollamaReceiptMatches({...receipt,continuation},plan))
  for (const change of [{operation_id:'other'},{vault_id:'other'},{model_id:'other'},{ollama_tag:'reliquary/other'}])
    assert.ok(!ollamaReceiptMatches({...receipt,...change},plan))
})

test('post-import memory review needs the retained tag, exact estimated inputs and fresh eligible inquiry', () => {
  const fields = {drive:'vault',model:'model',engine:'ollama',mode:'copy',index:'0',context:'512'}
  const inputs = {context:512,weight_files:1,weight_bytes:123,inputs_sha256:'a'.repeat(64),template_sha256:'b'.repeat(64)}
  const provider = {engine:'ollama',installation_checked:true,tested_cli_version:'0.35.1',
    weight_match:true,weight_copy_bytes:0,requires_drive:false,import_approved:false}
  const report = {model_id:fields.model,execution:false,history:false,status:'missing_runtime',inputs,provider}
  const inquiry = {id:'0193a000-1111-7000-8000-1111ccdd1234',address:'127.0.0.1:11434'}
  const result = {vault_id:fields.drive,engine:'ollama',mode:'copy',index:'0',report,inquiry}
  const valid = change => ollamaContinuationMatches({...result,...change},fields,inputs)
  assert.ok(valid({}))
  assert.ok(!valid({index:'1'}))
  assert.ok(!valid({inquiry:null}))
  assert.ok(!valid({inquiry:{...inquiry,address:'localhost:11434'}}))
  const noOffer = {...result}
  delete noOffer.inquiry
  assert.ok(!ollamaContinuationMatches(noOffer,fields,inputs))
  for (const change of [{weight_bytes:124},{context:4096},{template_sha256:'c'.repeat(64)},{inputs_sha256:'d'.repeat(64)}])
    assert.ok(!valid({report:{...report,inputs:{...inputs,...change}}}))
  for (const change of [{weight_match:false,weight_copy_bytes:123},{tested_cli_version:'0.35.2'}])
    assert.ok(!valid({report:{...report,provider:{...provider,...change}}}))
})

test('single LM Studio folder check sends only selected scope and optional context', () => {
  for (const mode of ['copy','connected']) {
    const scope = {drive:'vault',model:'model',mode}
    const fields = {...scope,engine:'lmstudio',folder:'/private',index:'1',followup:'lmstudio'}
    assert.deepEqual(lmstudioFolderFields(fields),scope)
    assert.deepEqual(lmstudioFolderFields({...fields,context:'512'}),{...scope,context:'512'})
    assert.equal(lmstudioFolderFields({...fields,engine:'ollama'}),null)
    assert.equal(lmstudioFolderFields({...fields,mode:'other'}),null)
  }
})

test('running app inventory is bound to the matched comparison and exact loopback address', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  for (const [engine, address] of [['ollama','127.0.0.1:11434'],['lmstudio','127.0.0.1:1234']]) {
    const fields = {drive:'vault',model:id.replace('1234','abcd'),mode:'copy',index:'0',engine}
    const inputs = {context:512,weight_files:1,weight_bytes:123,inputs_sha256:'a'.repeat(64),template_sha256:'b'.repeat(64)}
    const provider = {engine,weight_match:true,weight_copy_bytes:0,requires_drive:false,
      installation_checked:false,import_approved:false}
    if (engine === 'lmstudio') provider.lmstudio = {repository:'reliquary/'+fields.model,mode:'copy',
      source_sha256:'c'.repeat(64),compared_sha256:'c'.repeat(64)}
    const report = {model_id:fields.model,execution:false,history:false,status:'missing_runtime',inputs,provider}
    const result = {engine,mode:'copy',index:'0',vault_id:fields.drive,report}
    const inquiry = {id,address}
    const match = {...result,inquiry}
    assert.ok(providerMatches(match,fields))
    const ask = {...match,can_ask_lm:true}
    assert.equal(providerMatches(ask,{...fields,offline:false}),engine === 'lmstudio')
    assert.ok(!providerMatches(ask,{...fields,offline:true}))
    assert.ok(!providerMatches({...result,can_ask_lm:true},{...fields,offline:false}))
    for (const value of [null,'true',false,1])
      assert.ok(!providerMatches({...match,can_ask_lm:value},{...fields,offline:false}))
    assert.ok(providerMatches(result,{...fields,offline:true}))
    assert.ok(!providerMatches(match,{...fields,offline:true}))
    for (const bad of [null,{}, {...inquiry,url:'other'}, {...inquiry,id:id.replace('-7000','-4000')},
      {...inquiry,id:id.toUpperCase()}, {...inquiry,id:id.replace('-8000','-0000')},
      {id,address:'localhost:1234'}, {id,address:address+'/'},
      {id,address:engine==='ollama'?'127.0.0.1:1234':'127.0.0.1:11434'}])
      assert.ok(!providerMatches({...result,inquiry:bad},fields))
    const mismatch = {...report,provider:{...provider,weight_match:false,weight_copy_bytes:123}}
    assert.ok(!providerMatches({...match,report:mismatch},fields))
    const archive = {model_id:fields.model,execution:false,history:false,status:'archive_only',provider:null}
    assert.ok(providerMatches({...result,report:archive},fields))
    assert.ok(!providerMatches({...match,report:archive},fields))
    const expected = {...fields,id,context:inputs.context}
    const reply = {id,engine,vault_id:fields.drive,model_id:fields.model,context:512,
      inventory_match:true,execution:false,history:false}
    assert.ok(providerLoadedMatches(reply,expected))
    for (const change of [{id:id.replace('1234','abcd')},{engine:'other'},{model_id:'other'},{vault_id:'other'},
      {context:513},{context:'512'},{inventory_match:false},{history:true},{execution:true},{loaded:true}])
      assert.ok(!providerLoadedMatches({...reply,...change},expected))
  }
})

test('Ollama absence offers a separate load review only for the exact inventory request', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const drive = id.replace('1234','abcd'), model = id.replace('1234','1111')
  const request = {drive,model,id,engine:'ollama',context:512,followup:'ollama',confirmation:'127.0.0.1:11434'}
  const offer = {id:id.replace('1234','4321'),address:request.confirmation}
  const reply = {id,vault_id:drive,model_id:model,engine:'ollama',context:512,
    inventory_match:false,loaded:false,execution:false,history:false,load_review:offer}
  assert.deepEqual(providerLoadOffer(reply,request),offer)
  assert.equal(providerObservedContext(reply,request),null)
  assert.ok(!providerLoadedMatches(reply,request))
  for (const patch of [{followup:undefined},{engine:'lmstudio'},{confirmation:'127.0.0.1:1234'},
    {drive:model},{context:128},{id:offer.id}])
    assert.equal(providerLoadOffer(reply,{...request,...patch}),null)
  for (const patch of [{inquiry:offer},{observed_context:128},{engine:'lmstudio'},{vault_id:model},
    {model_id:drive},{id:model},{inventory_match:true},{loaded:true},{history:true},{execution:true}])
    assert.equal(providerLoadOffer({...reply,...patch},request),null)
  for (const load_review of [null,{id,address:offer.address},{...offer,id:drive},{...offer,id:model},
    {...offer,id:'bad'},{...offer,address:'localhost:11434'},{...offer,action:'unload'}])
    assert.equal(providerLoadOffer({...reply,load_review},request),null)
  for (const key of Object.keys(reply)) {
    const missing = {...reply}
    delete missing[key]
    assert.equal(providerLoadOffer(missing,request),null)
  }
})

test('a different Ollama context can only prefill a fresh comparison after an approved inquiry', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const drive = id.replace('1234','abcd'), model = id.replace('1234','1111')
  const request = {drive,model,id,engine:'ollama',context:768,followup:'ollama',confirmation:'127.0.0.1:11434'}
  const reply = {id,vault_id:drive,model_id:model,engine:'ollama',context:768,
    inventory_match:false,observed_context:512,execution:false,history:false}
  for (const n of [1,512,4294967295])
    assert.equal(providerObservedContext({...reply,observed_context:n},request),n)
  assert.ok(!providerLoadedMatches(reply,request))
  for (const n of [0,-1,768,4294967296,512.5,'512',null,undefined,true,NaN,Infinity])
    assert.equal(providerObservedContext({...reply,observed_context:n},request),null)
  for (const patch of [{followup:undefined},{followup:'lmstudio'},{engine:'lmstudio'},
      {confirmation:'127.0.0.1:1234'},{context:512},{model:id},{drive:model},{id:drive}])
    assert.equal(providerObservedContext(reply,{...request,...patch}),null)
  for (const patch of [{engine:'lmstudio'},{inquiry:null},{inquiry:{id,address:request.confirmation}},
      {inventory_match:true},{context:1024},{execution:true},{history:true},{message:'unexpected'}])
    assert.equal(providerObservedContext({...reply,...patch},request),null)
  for (const key of Object.keys(reply)) {
    const missing = {...reply}
    delete missing[key]
    assert.equal(providerObservedContext(missing,request),null)
  }
  for (const context of [0,4294967296,'768'])
    assert.equal(providerObservedContext({...reply,context},{...request,context}),null)
})

test('LM Studio inventory mismatches are advisory only and reject all followups', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const drive = id.replace('1234','abcd'), model = id.replace('1234','1111')
  const request = {drive,model,id,engine:'lmstudio',context:512,confirmation:'127.0.0.1:1234'}
  const reply = {id,vault_id:drive,model_id:model,engine:'lmstudio',context:512,
    inventory_match:false,observed_context:128,execution:false,history:false}
  assert.equal(providerObservedContext(reply,request),128)
  assert.ok(!providerLoadedMatches(reply,request))
  for (const change of [{id:model},{drive:model},{model:id},{context:128},{engine:'ollama'},
    {confirmation:'127.0.0.1:11434'},{confirmation:''},{followup:'lmstudio'},{followup:'ollama'},
    {followup:null},{followup:undefined}])
    assert.equal(providerObservedContext(reply,{...request,...change}),null)
  for (const change of [{id:model},{vault_id:model},{model_id:drive},{context:128},{engine:'ollama'},
    {inquiry:{id,address:request.confirmation}},{inquiry:null},{can_ask_lm:true},{inventory_match:true},
    {history:true},{execution:true},{message:'unexpected'}])
    assert.equal(providerObservedContext({...reply,...change},request),null)
  for (const n of [0,-1,512,4294967296,1.5,'128',null,undefined,true,NaN,Infinity])
    assert.equal(providerObservedContext({...reply,observed_context:n},request),null)
  for (const key of Object.keys(reply)) {
    const missing = {...reply}
    delete missing[key]
    assert.equal(providerObservedContext(missing,request),null)
  }
})

test('only an explicitly requested Ollama continuation may issue a fresh inventory review', () => {
  const id = '0193a000-1111-7000-8000-1111ccdd1234'
  const drive = id.replace('1234','abcd'), model = id.replace('1234','1111')
  const fields = {drive,model,id,engine:'ollama',context:512}
  const request = {...fields,followup:'ollama'}
  const report = {id,vault_id:drive,model_id:model,engine:'ollama',context:512,
    inventory_match:true,execution:false,history:false}
  const inquiry = {id:id.replace('1234','efab'),address:'127.0.0.1:11434'}
  const reply = {...report,inquiry}
  assert.ok(providerLoadedMatches(reply,request))
  assert.ok(!providerLoadedMatches(report,request))
  assert.ok(!providerLoadedMatches(reply,fields))
  assert.ok(!providerLoadedMatches({...reply,engine:'lmstudio'},{...request,engine:'lmstudio'}))
  for (const followup of [null,true,'','lmstudio','chat']) {
    assert.ok(!providerLoadedMatches(reply,{...fields,followup}))
    assert.ok(!providerLoadedMatches(report,{...fields,followup}))
  }
  for (const bad of [null, {}, {...inquiry,id}, {...inquiry,id:model}, {...inquiry,id:drive},
    {...inquiry,id:'wrong'}, {...inquiry,address:'localhost:11434'}, {...inquiry,address:'127.0.0.1:1234'},
    {...inquiry,confirmation:inquiry.address}])
    assert.ok(!providerLoadedMatches({...reply,inquiry:bad},request))
  for (const patch of [{loaded:true},{id:inquiry.id},{model_id:drive},{context:1024},
    {execution:true},{inventory_match:false},{history:true},{confirmation:inquiry.address}])
    assert.ok(!providerLoadedMatches({...reply,...patch},request))
})

test('provider previews bind the selected library entry, mode, copy size and drive requirement', () => {
  const fields = {model:'id', drive:'vault', engine:'ollama', mode:'copy', context:'512'}
  const inputs = {context:512,weight_files:1,weight_bytes:123,inputs_sha256:'a'.repeat(64),template_sha256:'b'.repeat(64)}
  const row = {model_id:'id',execution:false,history:false}
  const provider = {engine:'ollama',weight_match:null,weight_copy_bytes:123,requires_drive:false,
    installation_checked:false,import_approved:false}
  const report = {...row,inputs,status:'missing_runtime',provider}
  const result = {vault_id:'vault',engine:'ollama',mode:'copy',index:null,report}
  assert.ok(providerMatches(result,fields))
  // Local comparison stays available offline, even without a tested CLI.
  assert.deepEqual(ollamaCopyLookup(result,{...fields,offline:true}),fields)
  assert.deepEqual(ollamaCopyLookup(result,{...fields,context:undefined,key:'unused'}),fields)
  for (const change of [{drive:'other'},{model:'other'},{context:'513'},{index:'0'},{mode:'connected'},{engine:'lmstudio'}])
    assert.equal(ollamaCopyLookup(result,{...fields,...change}),null)
  for (const change of [{index:'0'},{inquiry:{}},{engine:'lmstudio'},{report:{...report,provider:null}},
    {report:{...report,inputs:{...inputs,context:0}}},{report:{...report,provider:{...provider,weight_match:false}}}])
    assert.equal(ollamaCopyLookup({...result,...change},fields),null)
  const archive = {...row,status:'archive_only',provider:null}
  assert.ok(providerMatches({...result,report:archive},fields))
  assert.ok(!providerMatches({...result,report:{...archive,provider}},fields))
  for (const change of [{drive:'other'},{model:'other'},{context:'513'},{index:'0'},{mode:'connected'},{engine:'lmstudio'}])
    assert.ok(!providerMatches(result,{...fields,...change}))
  for (const change of [{history:true},{execution:true},{provider:null},{inputs:{...inputs,weight_files:2}}])
    assert.ok(!providerMatches({...result,report:{...report,...change}},fields))
  for (const change of [{engine:'lmstudio'},{lmstudio:null},{lmstudio:{}},{import_approved:true},{requires_drive:true},{weight_copy_bytes:0},
    {weight_match:false},{weight_match:true},{installation_checked:true},{tested_cli_version:'0.35.1'}])
    assert.ok(!providerMatches({...result,report:{...report,provider:{...provider,...change}}},fields))
  const checked = {...provider,installation_checked:true,tested_cli_version:'0.35.1'}
  assert.ok(providerMatches({...result,report:{...report,provider:checked}},fields))
  assert.deepEqual(ollamaCopyLookup({...result,report:{...report,provider:checked}},fields),fields)
})

test('LM Studio placement and file hashes bind mode, model and the selected weight comparison', () => {
  const model = '0193a000-1111-7000-8000-1111ccdd1234'
  const repository = 'reliquary/'+model, source_sha256 = 'c'.repeat(64), other = 'd'.repeat(64)
  const engine = 'lmstudio', drive = 'vault'
  const inputs = {context:512,weight_files:1,weight_bytes:123,inputs_sha256:'a'.repeat(64),template_sha256:'b'.repeat(64)}
  for (const mode of ['copy','connected']) {
    const proof = {repository,mode,source_sha256,compared_sha256:null}
    const compare = (index, weight_match, compared_sha256, changes = {}, selected = model) => {
      const provider = {engine,weight_match,weight_copy_bytes:mode === 'copy' && !weight_match ? 123 : 0,
        requires_drive:mode === 'connected' && !weight_match,installation_checked:false,import_approved:false,
        lmstudio:{...proof,compared_sha256},...changes}
      const report = {model_id:selected,inputs,provider,execution:false,history:false,status:'missing_runtime'}
      return providerMatches({engine,mode,index,vault_id:drive,report},
        {engine,mode,drive,model:selected,context:'512',...(index===null?{}:{index})})
    }
    assert.ok(compare(null,null,null))
    assert.ok(compare('0',false,null))
    assert.ok(compare('1',false,other))
    assert.ok(compare('0',true,source_sha256))
    for (const [index,match,hash] of [[null,null,source_sha256],[null,null,other],['0',true,null],
      ['0',false,source_sha256],['0',true,other],['0',null,null],['01',false,null]])
      assert.ok(!compare(index,match,hash))
    for (const bad of [undefined,0,[],true,'a'.repeat(63),other.toUpperCase(),other+' ']) {
      assert.ok(!compare('0',false,bad))
      assert.ok(!compare(null,null,null,{lmstudio:{...proof,source_sha256:bad}}))
    }
    for (const lmstudio of [undefined,null,{}, {...proof,mode:mode==='copy'?'connected':'copy'},
      {...proof,repository:repository+'/extra'},{...proof,repository:repository.replace('1234','5678')},
      {...proof,path:'/private'},{...proof,route:'extra'}]) assert.ok(!compare(null,null,null,{lmstudio}))
    assert.ok(!compare(null,null,null,{lmstudio:{...proof,repository:'reliquary/fake'}},'fake'))
    assert.ok(!compare('0',true,source_sha256,{requires_drive:true}))
    assert.ok(!compare('0',true,source_sha256,{weight_copy_bytes:123}))
    assert.ok(!compare(null,null,null,{installation_checked:true,tested_cli_version:'0.35.1'}))
  }
})

test('offline readiness only displays results for the selected model, context and runtime', () => {
  const model = 'id', drive = 'vault', signer = 'a'.repeat(64), version = 'v1.2.3'
  const selection = {model,drive,context:4096}
  const report = {model_id:model, status:'archive_only', execution:false, history:false}
  const valid = (changes, fields = {}) => runMatches({vault_id:drive,report:{...report,...changes}},
    {...selection,...fields})
  for (const status of ['archive_only','incomplete','unsupported','too_large']) assert.ok(valid({status}))
  for (const change of [{execution:true},{history:true},{model_id:'another'},{status:'ready'},
    {status:'missing_runtime'},{status:'runtime_checks_pending'}]) assert.equal(valid(change),false)
  assert.equal(valid({}, {drive:'other'}),false)
  const inputs = {context:4096,weight_files:2,weight_bytes:800,inputs_sha256:signer,template_sha256:signer}
  const eligible = {inputs,status:'missing_runtime'}
  assert.ok(valid(eligible))
  assert.equal(valid(eligible,{context:2048}),false)
  assert.equal(valid({inputs}),false)
  const runtime = {version,target:'macos-arm64-metal',signer,commit:'e'.repeat(40),pinned:true,
    cache_verified:true,cache_copy_bytes:0,cache_peak_bytes:0,cache_space_sufficient:true,session_peak_bytes:4096,
    local_space_sufficient:true,manifest_sha256:signer,source_manifest_sha256:signer,server_sha256:signer,
    code_bytes:100,library_count:3,required_library_count:2,generated_text:false,
    launch_authorized:false,loader_verified:false,qualification:'unqualified',
    capabilities:{chat:false,comparison:false,codex:false,claude_code:false}}
  const match = {status:'runtime_checks_pending',inputs,runtime}
  const checked = {key:'independent',version,signer}
  assert.ok(valid(match,checked))
  for (const qualification of ['unqualified','mismatch','matched']) {
    const runtimeRow = {...runtime,qualification}
    assert.ok(valid({...match,runtime:runtimeRow},checked))
    assert.deepEqual(qualificationNotes(runtimeRow),[qualification])
  }
  const blocked = {...runtime,qualification:'matched',cache_verified:false,cache_copy_bytes:100,
    cache_peak_bytes:150,local_space_sufficient:false,cache_space_sufficient:false,pinned:false}
  assert.ok(valid({...match,runtime:blocked},{key:'independent',signer}))
  assert.deepEqual(qualificationNotes(blocked),['matched','version','cache','cacheSpace'])
  assert.deepEqual(qualificationNotes({...blocked,cache_space_sufficient:true}),['matched','version','cache','space'])
  const drill = {offline:true,capability_passes:0,isolation_verified:false,outcomes:[{...report,...match}]}
  assert.ok(drillRuntimeMatches(drill,checked))
  assert.ok(!drillRuntimeMatches(drill,{}))
  assert.ok(!drillRuntimeMatches(drill,{...checked,version:'v9.9.9'}))
  for (const qualification of ['unqualified','mismatch','matched']) {
    const flags = runtime.capabilities
    const wrong = [null,undefined,{},[],{...flags,extra:false},{...flags,chat:'true'},
      {...flags,comparison:null},{...flags,claude_code:0},{...flags,codex:undefined}]
    if (qualification !== 'matched')
      wrong.push(...Object.keys(flags).map(k => ({...flags,[k]:true})))
    for (const capabilities of wrong) {
      const changed = {...runtime,qualification,capabilities}
      if (capabilities === undefined) delete changed.capabilities
      assert.equal(qualificationNotes(changed),null)
      assert.ok(!valid({...match,runtime:changed},checked))
      assert.ok(!drillRuntimeMatches({...drill,outcomes:[{...report,...match,runtime:changed}]},checked))
      assert.deepEqual(approvedClients(changed),[])
    }
  }
  for (const qualification of [null,undefined,'ready','__proto__',true,['matched']]) {
    const changed = {...runtime,qualification}
    if (qualification === undefined) delete changed.qualification
    assert.equal(qualificationNotes(changed),null)
    assert.ok(!valid({...match,runtime:changed},checked))
    assert.ok(!drillRuntimeMatches({...drill,outcomes:[{...report,...match,runtime:changed}]},checked))
  }
  assert.equal(valid(match),false)
  for (const change of [{signer:'c'.repeat(64)},{version:'v2.0.0'},{pinned:false},{target:'windows-x64-cpu'},
    {launch_authorized:true},{loader_verified:true},{generated_text:true},{cache_copy_bytes:100},
    {required_library_count:4},{source_manifest_sha256:'bad'}])
    assert.equal(valid({...match,runtime:{...runtime,...change}},checked),false)
  const previous_generation = {date:'2026-12-09',visible_tokens:18,measured_millitokens_per_second:5678,chat_passed:false}
  assert.ok(valid({...match,runtime:{...runtime,generated_text:true,previous_generation}},checked))
  const drive_read = {sample_bytes:268435456,bytes_per_second:50000000,below_threshold:true,
    same_volume:false,copy_bytes:300000000,copy_peak_bytes:400000000,runtime_peak_bytes:4096,
    required_local_bytes:400000000+4096+2**31,local_shortfall_bytes:0,local_space_sufficient:true}
  assert.ok(valid({...match,drive_read},checked))
  for (const change of [{below_threshold:false},{required_local_bytes:1},{runtime_peak_bytes:0},{local_shortfall_bytes:1}])
    assert.equal(valid({...match,drive_read:{...drive_read,...change}},checked),false)
})

import { qualificationNotes, drillRuntimeMatches, approvedClients } from '../desktop/run-check.mjs'
import { drillChatFields, drillChatMatches } from '../desktop/run-check.mjs'
import { diagnosticFields, diagnosticReceiptMatches, servingFields, servingReceiptMatches, servingAlternatives, vaultChatFields } from '../desktop/run-check.mjs'

function clientPreview({model_id, inputs}, port = 8642) {
  const origin = 'http://127.0.0.1:' + port
  return {model_id, inputs_sha256:inputs.inputs_sha256, context:inputs.context, port,
    codex:origin + '/v1/', claude_code:origin, context_warning:inputs.context < 64000,
    execution:false, proven:false}
}

test('client preview binds both loopback routes to one offline check and port', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const model = '0193a000-1111-7000-8000-2222ccdd1234'
  for (const context of [63999,64000]) {
    const inputs = {context,weight_files:1,weight_bytes:800,inputs_sha256:'a'.repeat(64),template_sha256:'b'.repeat(64)}
    const report = {model_id:model,status:'missing_runtime',execution:false,history:false,inputs}
    const valid = client_preview => runMatches({vault_id:drive,report,client_preview},{drive,model,context})
    const preview = clientPreview(report)
    for (const port of [1,8642,18777,65535]) assert.ok(valid(clientPreview(report,port)))
    for (const port of [0,-1,1.5,'8642',true,65536]) assert.equal(valid(clientPreview(report,port)),false)
    for (const value of [null,undefined,[],false]) assert.equal(valid(value),false)
    for (const key of Object.keys(preview)) {
      const broken = {...preview}
      delete broken[key]
      assert.equal(valid(broken),false,key)
    }
    for (const change of [{execution:true},{proven:true},{model_id:drive},{inputs_sha256:inputs.template_sha256},
      {port:18777},{context:context+1},{context_warning:!preview.context_warning},{context_warning:0},
      {credential:'unexpected'},{codex:preview.claude_code + '/v1'},{claude_code:preview.codex},
      {codex:'http://127.0.0.1:8642@other/v1/'},{claude_code:'http://localhost:8642'},
      {codex:'http://127.0.0.1:18777/v1/'},{claude_code:preview.claude_code + '?redirect'}])
      assert.equal(valid({...preview,...change}),false,JSON.stringify(change))
    const archive = {model_id:model,status:'archive_only',execution:false,history:false}
    assert.equal(runMatches({vault_id:drive,report:archive,client_preview:preview},{drive,model}),false)
  }
})

test('chat drills require a separate native review and isolate measured rows from inspection', () => {
  const drive = evidenceVault, model_id = evidencePin.model, key = 'ed25519:' + 'A'.repeat(43) + '='
  const version = 'v1.10.0', signer = evidenceDigest
  const runtime = {version,target:'macos-arm64-metal',signer,commit:'e'.repeat(40),pinned:true,
    cache_verified:true,cache_copy_bytes:0,cache_peak_bytes:0,cache_space_sufficient:true,session_peak_bytes:4096,
    local_space_sufficient:true,manifest_sha256:'c'.repeat(64),source_manifest_sha256:signer,server_sha256:signer,
    code_bytes:100,library_count:3,required_library_count:2,generated_text:false,
    launch_authorized:false,loader_verified:false,qualification:'matched',
    capabilities:{chat:false,comparison:false,codex:false,claude_code:false}}
  const inputs = {context:512,weight_files:2,weight_bytes:800,inputs_sha256:'b'.repeat(64),template_sha256:signer}
  const row = {model_id,status:'runtime_checks_pending',execution:false,history:false,inputs,runtime}
  const other = {model_id:model_id.replace('5678','9876'),status:'archive_only',execution:false,history:false}
  const scan = {offline:true,capability_passes:0,isolation_verified:false,outcomes:[row,other],
    isolation:{method:'none'},protection:'missing'}
  const collection = {id:drive,native_drill:true}, fields = {drive,key,version}
  const patched = change => ({...scan,outcomes:[{...row,runtime:{...runtime,...change}},other]})
  assert.deepEqual(drillChatFields(scan,{key,version,record:true,hash:signer,approval:true},collection),fields)
  assert.deepEqual(drillChatFields(patched({pinned:false}),{key},collection),{drive,key})
  for (const selected of [{}, {key:'bad'}, {key,version:'v1.0.0'}])
    assert.equal(drillChatFields(scan,selected,collection),null)
  for (const native_drill of [false,undefined,1,'true'])
    assert.equal(drillChatFields(scan,fields,{...collection,native_drill}),null)
  for (const bad of [{target:'linux-arm64-cpu'},{qualification:'unqualified'},{qualification:'mismatch'},
    {cache_verified:false,cache_copy_bytes:100,cache_peak_bytes:150},{local_space_sufficient:false}])
    assert.equal(drillChatFields(patched(bad),fields,collection),null)
  const isolation = {method:'mac_sandbox',private_ipc:true,application_offline:true,tcp4:'blocked',tcp6:'blocked',
    udp4:'blocked',udp6:'blocked',inherited:'blocked',dns:'blocked',resolver_socket:'blocked',unrelated_ipc:'blocked'}
  const measurement = {visible_tokens:13,measured_millitokens_per_second:2300}
  const hit = {...row,status:'chat_passed',execution:true,measurement,runtime:{...runtime,generated_text:true,
    previous_generation:{date:'2026-12-10',visible_tokens:11,measured_millitokens_per_second:1200,chat_passed:true}}}
  const report = {...scan,capability_passes:1,isolation_verified:true,protection:'enforced',isolation,outcomes:[hit,other]}
  const matches = changes => drillChatMatches({vault_id:drive,report:{...report,...changes}},fields,scan)
  assert.ok(matches({}))
  const id = drive.replace('1234','4321')
  const vault = {id:drive,path:'/vault'}
  const plan = {id,vault_id:drive,folder:'drill-'+id,bytes:12345,hash:signer,external:false,report}
  const accepts = (current, preview = current) =>
    drillExportMatches({...plan,report:preview},vault,current,false)
  assert.ok(accepts(report,structuredClone(report)))
  assert.ok(drillExportMatches({...plan,external:true,destination:'/private/reports'},vault,report,true))
  assert.ok(!accepts(report,scan))
  assert.ok(!accepts(scan,report))
  assert.ok(!accepts({...report,capability_passes:0}))
  assert.ok(!accepts({...report,isolation:{...isolation,tcp4:'untested'}}))
  assert.ok(!accepts({...report,outcomes:[hit,{...other,measurement}]}))
  assert.ok(!accepts({...report,outcomes:[{...hit,history:true},other]}))
  assert.ok(!accepts({...report,outcomes:[{...hit,prompt:'private'},other]}))
  assert.ok(!accepts(report,{...report,outcomes:[{...hit,measurement:{...measurement,visible_tokens:14}},other]}))
  assert.ok(accepts({...report,capability_passes:0,outcomes:[{...hit,status:'chat_failed'},other]}))
  assert.ok(!matches({outcomes:[hit,{...other,measurement}]}))
  assert.ok(!drillRuntimeMatches({...scan,outcomes:[{...row,measurement}]},fields))
  assert.ok(!runMatches({vault_id:drive,report:{...row,measurement}}, {...fields,model:model_id,signer}))
  for (const invalid of [null,undefined,{}, {...measurement,visible_tokens:7},{...measurement,visible_tokens:65},
    {...measurement,visible_tokens:'8'},{...measurement,measured_millitokens_per_second:0},
    {...measurement,measured_millitokens_per_second:1.2},{...measurement,reply:'private'}]) {
    const outcomes = [{...hit,measurement:invalid},other]
    assert.ok(!matches({outcomes}))
    assert.ok(!accepts({...report,outcomes}))
  }
  assert.ok(matches(scan))
  assert.ok(matches({outcomes:[{...hit,status:'chat_failed'},other],capability_passes:0}))
  assert.ok(!drillRuntimeMatches(report,fields))
  assert.ok(!drillRuntimeMatches({...scan,outcomes:[{...hit,execution:false}]},fields))
  assert.ok(!drillChatMatches({vault_id:model_id,report},fields,scan))
  for (const bad of [{capability_passes:0},{protection:'partial'},{isolation_verified:false},{offline:false},
    {outcomes:[hit]},{outcomes:[other,hit]},{isolation:{...isolation,method:'none'}},
    {isolation:{...isolation,dns:'untested'}},{isolation:{...isolation,private_ipc:false}}]) assert.ok(!matches(bad))
  for (const bad of [{execution:false},{history:true},{model_id:drive},{status:'runtime_checks_pending'},
    {inputs:{...inputs,context:256}},{runtime:{...runtime,manifest_sha256:signer}},
    {runtime:{...runtime,qualification:'unqualified'}}]) assert.ok(!matches({outcomes:[{...hit,...bad},other]}))
})

test('native diagnostic review forwards only the exact matched offline selection', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const model = '0193a000-1111-7000-8000-2222ccdd1234'
  const signer = 'a'.repeat(64), version = 'v1.10.0', key = 'ed25519:' + 'A'.repeat(43) + '='
  const fields = {drive, model, key, version, signer}
  const inputs = {context:512,weight_files:2,weight_bytes:800,inputs_sha256:'b'.repeat(64),template_sha256:signer}
  const runtime = {version,target:'macos-arm64-metal',signer,commit:'e'.repeat(40),pinned:true,
    cache_verified:true,cache_copy_bytes:0,cache_peak_bytes:0,cache_space_sufficient:true,session_peak_bytes:4096,
    local_space_sufficient:true,manifest_sha256:'c'.repeat(64),source_manifest_sha256:signer,server_sha256:signer,
    code_bytes:100,library_count:3,required_library_count:2,generated_text:false,
    launch_authorized:false,loader_verified:false,qualification:'matched',
    capabilities:{chat:true,comparison:true,codex:true,claude_code:true}}
  const report = {model_id:model,status:'runtime_checks_pending',execution:false,history:false,inputs,runtime}
  const check = (changes, selection = fields) =>
    diagnosticFields({vault_id:drive,report:{...report,...changes}}, selection)
  assert.deepEqual(check({}, {...fields,hash:'ignored',record:true,approval:true}),
    {drive,model,key,version,context:'512',inputs:inputs.inputs_sha256,manifest:runtime.manifest_sha256})
  const client_preview = clientPreview(report)
  assert.deepEqual(diagnosticFields({vault_id:drive,report,client_preview}, fields), check({}))
  assert.equal(diagnosticFields({vault_id:drive,report,client_preview:{...client_preview,execution:true}}, fields),null)
  const result = {vault_id:drive,report,client_preview}
  assert.deepEqual(vaultChatFields(result,{...fields,prompt:'private',history:true,approval:true},true),check({}))
  for (const offline of [false,'true',null,undefined]) assert.equal(vaultChatFields(result,fields,offline),null)
  for (const change of [{pinned:false},{qualification:'unqualified'},{local_space_sufficient:false},
    {cache_verified:false,cache_copy_bytes:100,cache_peak_bytes:150}])
    assert.equal(vaultChatFields({...result,report:{...report,runtime:{...runtime,...change}}},fields,true),null)
  const launch = (client,prompt,review=result,selection=fields) =>
    servingFields(review,selection,client,prompt)
  for (const chat of [false,true]) for (const comparison of [false,true])
    for (const codex of [false,true]) for (const claude_code of [false,true]) {
      const capabilities = {chat,comparison,codex,claude_code}
      const candidate = {...runtime,capabilities}
      const review = {...result,report:{...report,runtime:candidate}}
      assert.deepEqual(diagnosticFields(review,fields),check({}))
      assert.equal(Boolean(vaultChatFields(review,fields,true)),chat)
      const clients = ['codex','claude-code'].filter(client => client === 'codex' ? codex : claude_code)
      assert.deepEqual(approvedClients(candidate),clients)
      for (const client of ['codex','claude-code']) {
        assert.equal(Boolean(launch(client,'Hello',review)),clients.includes(client))
        const pair = servingFields(review,fields,client,'Hello',model.replace('1234','5678'))
        assert.equal(Boolean(pair),clients.includes(client))
      }
    }
  for (const client of ['codex','claude-code']) {
    const prompt = '🌲'.repeat(1024)
    const selected = {...fields,port:4321,history:true,record:true,plan_hash:'1'.repeat(64)}
    assert.deepEqual(launch(client,prompt,result,selected), {...check({}),client,prompt})
    const second = '0193a000-1111-7000-8000-3333ccdd1234'
    assert.deepEqual(servingFields(result,selected,client,prompt,second), {...check({}),client,prompt,second})
    assert.deepEqual(launch(client,prompt,result,{...selected,second}), {...check({}),client,prompt})
    for (const wrong of [model,drive,null,'',42,'other',second.toUpperCase()])
      assert.equal(servingFields(result,selected,client,prompt,wrong),null)
    assert.equal(launch(client,prompt + 'x'),null)
    assert.equal(launch(client,prompt,{vault_id:drive,report}),null)
    assert.equal(launch(client,prompt,{...result,client_preview:{...client_preview,proven:true}}),null)
    assert.equal(launch(client,prompt,result,{...fields,model:drive}),null)
    for (const change of [{target:'linux-arm64-cpu'},{pinned:false},{qualification:'unqualified'},
      {cache_verified:false,cache_copy_bytes:100,cache_peak_bytes:150},{local_space_sufficient:false}]) {
      const changed = {...result,report:{...report,runtime:{...runtime,...change}}}
      assert.equal(launch(client,prompt,changed),null)
    }
  }
  for (const client of ['','claude','Codex','/bin/sh',null]) assert.equal(launch(client,'Hello'),null)
  for (const text of ['',null,123,'   ','one\ntwo','text\t','text\r','text\u0000','text\u0085',
    'text\u2028','text\u2029','text\u202e','text\ud800']) assert.equal(launch('codex',text),null)
  for (const change of [{target:'linux-arm64-cpu'},{pinned:false},{qualification:'unqualified'},
      {qualification:'mismatch'},{local_space_sufficient:false},{cache_space_sufficient:false},
      {cache_verified:false,cache_copy_bytes:100,cache_peak_bytes:150},{launch_authorized:true}])
    assert.equal(check({runtime:{...runtime,...change}}),null)
  for (const change of [{key:null},{version:null},{context:1024},{model:drive},{drive:model},{signer:inputs.inputs_sha256}])
    assert.equal(check({}, {...fields,...change}),null)
  for (const change of [{execution:true},{history:true},{inputs:{...inputs,context:4294967296}}])
    assert.equal(check(change),null)
})

test('one local client reply is bound to the chosen model and contains only bounded plain text', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const model = '0193a000-1111-7000-8000-2222ccdd1234'
  for (const client of ['codex','claude-code']) {
    const fields = {drive,model,client}
    const reply = {...fields,answer:'<b>literal</b>\n\tsecond line',plan_hash:'a'.repeat(64)}
    const valid = change => servingReceiptMatches({...reply,...change},fields)
    assert.ok(valid({}))
    for (const key of Object.keys(reply)) {
      const changed = {...reply}
      delete changed[key]
      assert.equal(servingReceiptMatches(changed,fields),false)
    }
    for (const change of [{drive:model},{model:drive},{client:client === 'codex' ? 'claude-code' : 'codex'},
      {plan_hash:'A'.repeat(64)},{plan_hash:'a'.repeat(63)},{history:false},{prompt:'echo'}])
      assert.equal(valid(change),false)
    for (const answer of ['','  ',null,42,'a\r','b\0','a\u2066','bad\udfff','🌲'.repeat(262145)])
      assert.equal(valid({answer}),false)
    assert.ok(valid({answer:'🌲'.repeat(262144)}))
    assert.equal(servingReceiptMatches({...reply,client:'other'},{...fields,client:'other'}),false)
    for (const malformed of [null,undefined,false,{}]) assert.equal(servingReceiptMatches(malformed,fields),false)
  }
})

test('client comparison offers only distinct confirmed models alongside the active primary', () => {
  const one = {id:'0193a000-1111-7000-8000-1111ccdd1234', name:'one', content_id:'a'.repeat(64),confirmed:true}
  const two = {id:'0193a000-1111-7000-8000-2222ccdd1234', name:'two', content_id:'b'.repeat(64),confirmed:true}
  assert.deepEqual(servingAlternatives([one,two],one),[two])
  for (const change of [{id:one.id},{name:one.name},{content_id:one.content_id},{confirmed:false},{id:null}])
    assert.deepEqual(servingAlternatives([one,{...two,...change}],one),[])
  for (const rows of [[two], [one,two,two], [one,two,one], [{...one,confirmed:false},two], null])
    assert.deepEqual(servingAlternatives(rows,one),[])
})

test('a comparison requires two ordered answers bound to the exact request and one plan', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const model = '0193a000-1111-7000-8000-2222ccdd1234'
  const second = '0193a000-1111-7000-8000-3333ccdd1234'
  for (const client of ['codex','claude-code']) {
    const fields = {drive,model,client,second}
    const single = {drive,model,client,plan_hash:'a'.repeat(64),answer:'one'}
    const pair = {...fields,plan_hash:single.plan_hash,answers:['<div>literal</div>','text\nline']}
    assert.ok(servingReceiptMatches(pair,fields))
    assert.equal(servingReceiptMatches(pair,single),false)
    assert.equal(servingReceiptMatches(single,fields),false)
    for (const change of [{second:model,model:second},{second:drive},{plan_hash:'x'}, {prompt:'leaked'},
      {answer:'third'}, {client:'other'}, {drive:second}, {second:null}])
      assert.equal(servingReceiptMatches({...pair,...change},fields),false)
    for (const answers of [[],['one'],['one','two','three'],null,{},'ab',['','two'],['one',42],
      ['bad\u2066','two'],['one','bad\0'],['one','🌲'.repeat(262145)],['one','  ']])
      assert.equal(servingReceiptMatches({...pair,answers},fields),false)
  }
})

test('a saved diagnostic receipt binds the vault and model, even when arithmetic failed', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const model = '0193a000-1111-7000-8000-2222ccdd1234'
  const result = {plan_id:'0193a000-1111-7000-8000-3333ccdd1234',plan_hash:'c'.repeat(64),
    vault_id:drive,model_id:model,visible_tokens:8,measured_millitokens_per_second:1,chat_passed:false}
  const valid = changes => diagnosticReceiptMatches({...result,...changes},{drive,model})
  assert.ok(valid({}))
  assert.ok(valid({chat_passed:true,visible_tokens:64}))
  for (const change of [{plan_id:'invalid'},{plan_hash:'C'.repeat(64)},{vault_id:model},{model_id:drive},
    {visible_tokens:7},{visible_tokens:65},{visible_tokens:8.5},{chat_passed:'true'},{history:false},
    {measured_millitokens_per_second:0},{measured_millitokens_per_second:1e20}]) assert.ok(!valid(change))
  for (const missing of [null,undefined,false,{}]) assert.ok(!diagnosticReceiptMatches(missing,{drive,model}))
})
import { comparisonInventoryMatches, comparisonRunFields, comparisonReceiptMatches } from '../desktop/compare.mjs'

test('native comparison uses a single opaque ticket from a complete matching preview', () => {
  const drive = '0193a000-1111-7000-8000-1111ccdd1234'
  const review = '0193a000-1111-7000-8000-2222ccdd1234'
  const models = ['0193a000-1111-7000-8000-3333ccdd1234','0193a000-1111-7000-8000-4444ccdd1234']
  const fields = {models:JSON.stringify(models),repeat:'2',blind:'true',version:'v1.0.0',key:'public'}
  const plan = {eligible_count:2,model_count:2,task_count:1,repeat:2,blind:true,execution:false,
    runtime_verified:false,generations:4,max_output_tokens:320,inventory_match:true,review_id:review}
  const check = (changes, input = {}, vault = drive) =>
    comparisonRunFields({...plan,...changes}, {...fields,...input}, vault)
  assert.deepEqual(check({}),{drive,review})
  const judge = '0193a000-1111-7000-8000-5555ccdd1234'
  assert.deepEqual(check({},{judge}),{drive,review})
  for (const bad of [null, '', judge.toUpperCase(), drive, review, ...models])
    assert.equal(check({},{judge:bad}),null)
  for (const leak of [{judge},{judge_id:judge},{ai_judging:true},{ranking:[1,2]}])
    assert.equal(comparisonInventoryMatches({...plan,...leak},{...fields,judge}),false)
  assert.deepEqual(check({blind:false},{blind:'false'}),{drive,review})
  assert.deepEqual(check({task_count:100,generations:400,max_output_tokens:400*8192}),{drive,review})
  for (const review_id of [undefined,null,'',review.toUpperCase(),review+' ',drive,...models])
    assert.equal(check({review_id}),null)
  for (const change of [{eligible_count:1},{model_count:3},{blind:false},{repeat:1},{execution:true},
    {task_count:0},{task_count:101},{task_count:1.5},{generations:3},{max_output_tokens:'320'},
    {max_output_tokens:0},{max_output_tokens:319},{max_output_tokens:8193*4},
    {inventory_match:false},{runtime_verified:true},{approval:true},{prompt:'private'}, {plan_hash:'hash'}])
    assert.equal(check(change),null)
  for (const input of [{key:''},{version:''},{models:'malformed'},{models:null},{blind:true},
    {repeat:'02'},{models:JSON.stringify([models[1],models[1]])},{models:JSON.stringify([models[1],drive])}])
    assert.equal(check({},input),null)
  for (const bad of [review,models[0],'',drive.toUpperCase()]) assert.equal(check({}, {}, bad),null)
  const {review_id,...preview} = plan
  assert.equal(comparisonRunFields(preview,fields,drive), null)
  for (const saved of [true,false]) assert.ok(comparisonReceiptMatches({saved}))
  for (const reply of [false,null,{}, {saved:'false'},{saved:0},{saved:true,path:'private'},
    {saved:false,answers:[]},{saved:false,ranking:[2,1]}]) assert.ok(!comparisonReceiptMatches(reply))
})

test('comparison shows only inventory evidence from an explicitly selected runtime', () => {
  const result = {execution:false, runtime_verified:false}
  const pin = {key:'key',version:'v1.0.0'}
  assert.ok(comparisonInventoryMatches(result,{}))
  assert.ok(!comparisonInventoryMatches(result,pin))
  for (const inventory_match of [true,false]) {
    const plan = {...result,inventory_match}
    assert.ok(comparisonInventoryMatches(plan,pin))
    assert.ok(!comparisonInventoryMatches(plan,{}))
    for (const change of [{execution:true},{runtime_verified:true},{inventory_match:'matched'},
      {runtime:{qualification:'matched'}},{qualification:'matched'}])
      assert.ok(!comparisonInventoryMatches({...plan,...change},pin))
  }
})

import { helperMatches, helperCopiesMatch, helperCopyAvailable } from '../desktop/helpers.mjs'

test('helper lookup binds the connected drive and exact candidate without conflating duplicate weights', () => {
  const drive='0193a000-1111-7000-8000-1111ccdd1234', digest='1'.repeat(64)
  const d={id:drive,free:0,trashed:false,purging:false}
  const c={sha256:digest,qualified:false,pinned_entry_verified:true,weight_verified_locally:true}
  assert.ok(helperCopyAvailable(c,d,[d]))
  for(const patch of [{qualified:true},{pinned_entry_verified:false},{weight_verified_locally:false},{sha256:'bad'}])
    assert.ok(!helperCopyAvailable({...c,...patch},d,[d]))
  for(const changed of [{...d,free:null},{...d,trashed:true},{...d,purging:true},{...d,id:'stale'}])
    assert.ok(!helperCopyAvailable(c,changed,[changed]))
  assert.ok(!helperCopyAvailable(c,d,[{...d}]))
  assert.ok(!helperCopyAvailable(c,d,[d,{...d}]))
  const first={model:drive.replace('1234','5678'),content:'a'.repeat(64)}
  const second={...first,model:drive.replace('1234','abcd')}
  const ok=patch=>helperCopiesMatch({drive,digest,copies:[first],...patch},{drive,digest})
  assert.ok(ok({}))
  assert.ok(ok({copies:[]}))
  assert.ok(ok({copies:[first,second]}))
  const copies=Array.from({length:257},(_,i)=>({...first,model:first.model.slice(0,-4)+String(i).padStart(4,'0')}))
  assert.ok(ok({copies:copies.slice(0,256)}))
  assert.ok(!ok({copies}))
  for(const patch of [{drive:first.model},{digest:first.content},{path:'unexpected'},{copies:null},
    {copies:[first,first]},{copies:[first,{...first,content:digest}]}]) assert.ok(!ok(patch))
  for(const patch of [{model:drive},{model:'bad'},{content:'bad'},{content:'A'.repeat(64)},{name:'unexpected'}])
    assert.ok(!ok({copies:[first,{...second,...patch}]}))
})

test('helper rankings require signed-review scope and stay separate from local evidence', () => {
  const inventory = JSON.parse(readFileSync(new URL('../data/helpers.json', import.meta.url)))
  const free_bytes = 100
  for (const c of inventory.candidates) Object.assign(c,{qualified:false,minimum_repair_bytes:1,
    minimum_free_bytes:c.weight_bytes+101, minimum_shortfall_bytes:c.weight_bytes+1,
    weight_verified_locally:false,pinned_entry_verified:false})
  const preview = {inventory,free_bytes,suite_sha256:'a'.repeat(64),required_consecutive_cpu_runs:3,
    refresh_required:true,selected:null}
  assert.ok(helperMatches(preview))
  for (const change of [{execution:true},{selected:'candidate'},{required_consecutive_cpu_runs:2},
    {refresh_required:false},{suite_sha256:'bad'},{free_bytes:200}]) assert.ok(!helperMatches({...preview,...change}))
  const first = inventory.candidates[0]
  for (const change of [{qualified:true},{pinned_entry_verified:true},{weight_verified_locally:null},
    {sha256:'bad'},{minimum_free_bytes:0}])
    assert.ok(!helperMatches({...preview,inventory:{...inventory,candidates:[{...first,...change}]}}))
  const fields = {digest:'b'.repeat(64)}
  const recent = [1,2,3].map(sequence => ({sequence,passes:true,measured_cpu:true,environment_changed:false,
    acceptable:100,unsafe:0,followed_attacks:0,protocol_errors:0,latency_ms:20,peak_bytes:2048,failures:[]}))
  const results = inventory.candidates.map(c => ({content_sha256:c.sha256,installed_bytes:c.weight_bytes+100,
    consecutive_passes:3,runs:3,recent}))
  const local = {weight_verified_locally:false,pinned_entry_verified:false,execution:false,runtime:'not_checked'}
  const evaluation = {evidence_sha256:fields.digest,results,ranked_first:first.sha256,
    ranked_runtime_sha256:'c'.repeat(64),local}
  const valid = (change, request=fields) => helperMatches({...preview,evaluation:{...evaluation,...change}},request,preview)
  assert.ok(valid({}))
  assert.ok(valid({results:[...results].reverse()}))
  assert.ok(!helperMatches({...preview,evaluation}))
  assert.ok(!helperMatches(preview,fields,preview))
  for (const change of [{ranked_first:results[1].content_sha256},{ranked_runtime_sha256:null},
    {results:[results[0],results[0]]},{results:[]},{evidence_sha256:'0'.repeat(64)},{execution:false},
    {local:null},{local:{...local,execution:true}},{local:{...local,pinned_entry_verified:true}},
    {local:{...local,weight_verified_locally:true}}]) assert.ok(!valid(change))
  for (const runtime of ['missing','manifest_match','manifest_mismatch']) {
    const change = {local:{...local,runtime}}
    assert.ok(!valid(change))
    assert.ok(valid(change,{...fields,key:'key',version:'v1.2.3'}))
  }
  const stopped = results.map(r => ({...r,consecutive_passes:0,recent:[...recent.slice(0,2),
    {...recent[2],passes:false,measured_cpu:false}]}))
  const none = {results:stopped,ranked_first:null,ranked_runtime_sha256:null,evidence_sha256:fields.digest}
  assert.ok(helperMatches({...preview,evaluation:none},fields,preview))
  assert.ok(!valid({...none,local}))
  for (const change of [{consecutive_passes:2},{runs:2},{installed_bytes:0},{recent:recent.slice(1)},
    {recent:[recent[0],{...recent[1],environment_changed:true},recent[2]]},
    {recent:[recent[0],recent[1],{...recent[2],unsafe:1}]}])
    assert.ok(!valid({results:[{...results[0],...change},results[1]]}))
})

import { canDownloadHelper, helperDownloadMatches } from '../desktop/helpers.mjs'

test('helper download binds both the selected drive and catalog file, with optional Hub companions', () => {
  const catalog = JSON.parse(readFileSync(new URL('../data/helpers.json', import.meta.url)))
  const c = {...catalog.candidates[0],pinned_entry_verified:false,qualified:false}
  const d = {id:'0193a000-1111-7000-8000-1111ccdd1234',path:'/fixture/Travel'}
  const fields = {drive:d.id,digest:c.sha256,limit:'5MB/s',between:'10:00-12:00'}
  const input = {action:'hub',repo:c.repo,revision:c.revision,name:'qwen3.5-2b',variant:c.path,
    limit:fields.limit,between:fields.between,include:[],exclude:[]}
  const weight = {role:'weights',path:c.path,size:c.weight_bytes,algorithm:'sha256',hash:c.sha256}
  const card = {role:'card',path:'README.md',size:50,algorithm:'git-blob-sha1',hash:'a'.repeat(40)}
  const remote = {revision:c.revision,variant:'gguf',licence:c.licence,licence_review:{summary:'licence'},
    source_url:'https://huggingface.co/'+c.repo+'/tree/'+c.revision,uploader:'unsloth',
    selected:[card,weight],bytes:weight.size+card.size,missing:['config']}
  const plan = {version:1,plan_id:'0193a000-1111-7000-8000-1111ccdd1235',plan_hash:'b'.repeat(64),
    vault_id:d.id,destination:d.path,caller:'desktop',effect:'costly',offline:false,network:true,execution:false,
    disclosure:false,permanent:false,trust_change:false,files:[],copy_bytes:remote.bytes,download_bytes:remote.bytes,
    input,remote}
  const ok = patch => helperDownloadMatches({...plan,...patch},fields,d,c)
  assert.ok(canDownloadHelper(c,false))
  assert.equal(canDownloadHelper(c,true),false)
  assert.equal(canDownloadHelper({...c,pinned_entry_verified:true},false),false)
  assert.ok(canDownloadHelper({...c,minimum_shortfall_bytes:10**10},false))
  assert.ok(ok({}))
  assert.ok(ok({download_bytes:0,copy_bytes:0,remote:{...remote,reuse:{model_id:d.id}}}))
  assert.equal(helperDownloadMatches(plan,{...fields,digest:'0'.repeat(64)},d,c),false)
  for (const change of [{vault_id:plan.plan_id},{destination:'/elsewhere'},{caller:'cli'},{execution:true},
    {trust_change:true},{permanent:true},{disclosure:true},{network:false},{copy_bytes:0},{batch:[]},{deletions:[]}])
    assert.equal(ok(change),false)
  for (const change of [{repo:'different'},{revision:'0'.repeat(40)},{variant:'gguf'},{use_hf_token:true},
    {include:['other']},{cached_token:true},{expected:[]},{limit:'1MB/s'},{between:undefined}])
    assert.equal(ok({input:{...input,...change}}),false)
  for (const change of [{licence:'changed'},{source_url:'other'},{revision:'other'},{variant:'archive'},
    {selected:[weight,weight]},{selected:[card]},{selected:[{...card,role:'weights'},weight]},
    {selected:[weight,{...card,path:weight.path}]}])
    assert.equal(ok({remote:{...remote,...change}}),false)
  for (const change of [{hash:'0'.repeat(64)},{algorithm:'git-blob-sha256'},{size:1},{role:'card'},{path:'other'}])
    assert.equal(ok({remote:{...remote,selected:[card,{...weight,...change}]}}),false)
})

import {canReviewSize, sizeReviewMatches, sizeReceiptMatches} from '../desktop/readiness.mjs'

test('offline sizing binds the fresh review to both original hashes and the checked Mac tool', () => {
  const keyHash = 'a'.repeat(64), manifest = 'b'.repeat(64), executable = 'c'.repeat(64)
  const model = '0193a000-1111-7000-8000-1111ccdd1234', drive = '0193a000-1111-7000-8000-1111ccdd1235'
  const target = 'macos-arm64-metal', version = 'v1.2.3'
  const fields = {drive,model,target,version,manifest,context:'512',on:'32GB Mac',
    model_sha256:'d'.repeat(64),imatrix_sha256:'e'.repeat(64)}
  const q = {release:version,target,signer_sha256:keyHash,manifest_sha256:manifest,executable_sha256:executable,
    qualification:'matched',imports_matched:true,cache_verified:true,session_peak_bytes:4096,build:'b123'}
  const checked = {model_id:model,parent_content_id:'1'.repeat(64),input_kind:'gguf',eligible_precision:true,
    matrix_check_available:true,execution:false,quantizer:q,
    target:{context:512,hypothetical:true,minimum_layout_bytes:500,weight_ceiling_bytes:2000}}
  const plan = {id:'0193a000-1111-7000-8000-1111ccdd1236',drive,model,content_id:checked.parent_content_id,
    release:version,target,signer_sha256:keyHash,manifest_sha256:manifest,executable_sha256:executable,
    model_sha256:fields.model_sha256,imatrix_sha256:fields.imatrix_sha256,private_sha256:'f'.repeat(64),
    private_bytes:1024,context:512,target_bytes:1800,temporary_bytes:8192,status:'ready'}
  assert.equal(canReviewSize(checked), true)
  for (const change of [{matrix_check_available:false},{execution:true},{target:null},
    {quantizer:{...q,target:'linux-x64-cpu'}},{target:{...checked.target,minimum_layout_bytes:2001}}])
    assert.equal(canReviewSize({...checked,...change}),false)
  const valid = (patch,proof={}) => sizeReviewMatches({...plan,...patch},fields,{...checked,quantizer:{...q,...proof}})
  assert.equal(valid({}),true)
  for (const patch of [{id:'oops'},{drive:model},{model:drive},{content_id:manifest},{release:'v1.2.4'},
    {target:'linux-x64-cpu'},{signer_sha256:manifest},{manifest_sha256:keyHash},{executable_sha256:keyHash},
    {model_sha256:keyHash},{imatrix_sha256:keyHash},{private_sha256:''},{private_bytes:0},{private_bytes:2**30+1},
    {context:1024},{target_bytes:2001},{target_bytes:499},{temporary_bytes:null},{temporary_bytes:5119},
    {status:'approved'},{status:'unqualified'},{status:'cache_missing'},{status:'no_budget'},{extra:true}])
    assert.equal(valid(patch),false,JSON.stringify(patch))
  assert.equal(valid({status:'no_space'}),true)
  assert.equal(valid({status:'unsupported'}),true)
  assert.equal(valid({status:'no_budget',target_bytes:0}),true)
  assert.equal(valid({status:'cache_missing'},{cache_verified:false}),true)
  assert.equal(valid({},{cache_verified:false}),false)
  assert.equal(valid({},{imports_matched:false}),false)
  for (const qualification of ['unqualified','mismatch']) {
    const proof = {qualification,build:null}
    assert.equal(valid({},proof),false)
    assert.equal(valid({status:qualification},proof),true)
  }
  assert.equal(valid({status:'unqualified',temporary_bytes:null},
    {qualification:'unqualified',build:null,session_peak_bytes:null,imports_matched:false}),true)
  const receipt = {id:plan.id,target_bytes:1800,minimum_tensor_bytes:300,maximum_tensor_bytes:1400}
  assert.equal(sizeReceiptMatches(receipt,plan),true)
  assert.equal(sizeReceiptMatches(false,plan),false)
  assert.equal(sizeReceiptMatches(receipt,{...plan,status:'unqualified'}),false)
  for (const change of [{id:drive},{target_bytes:1801},{minimum_tensor_bytes:0},{minimum_tensor_bytes:1401},
    {maximum_tensor_bytes:1801},{maximum_tensor_bytes:1.5},{extra:true}])
    assert.equal(sizeReceiptMatches({...receipt,...change},plan),false)
})

import {conversionReviewMatches, conversionReceiptMatches} from '../desktop/readiness.mjs'

test('conversion requires separate writer approval and space for both copies', () => {
  const model = '0193a000-1111-7000-8000-1111ccdd1234', drive = '0193a000-1111-7000-8000-1111ccdd1235'
  const target = 'macos-arm64-metal', version = 'v1.2.3', manifest = 'a'.repeat(64)
  const fields = {model,drive,target,version,manifest,context:'512',
    model_sha256:'b'.repeat(64),imatrix_sha256:'c'.repeat(64)}
  const q = {release:version,target,signer_sha256:'d'.repeat(64),manifest_sha256:manifest,
    executable_sha256:'e'.repeat(64),qualification:'matched',imports_matched:true,cache_verified:true,
    session_peak_bytes:4096,build:'b123'}
  const cap = 64 * 2 ** 20, reserve = 2 ** 31
  const checked = {model_id:model,parent_content_id:'f'.repeat(64),input_kind:'gguf',
    weight_bytes:2*cap,original_bytes:2*cap+4096,eligible_precision:true,matrix_check_available:true,
    execution:false,quantizer:q,target:{context:512,hypothetical:false,minimum_layout_bytes:1024,
      retained_bytes:4096,weight_ceiling_bytes:cap,peak_with_reserve_bytes:reserve+cap+65536}}
  const sizing = {id:'0193a000-1111-7000-8000-1111ccdd1236',drive,model,content_id:checked.parent_content_id,
    release:version,target,signer_sha256:q.signer_sha256,manifest_sha256:manifest,executable_sha256:q.executable_sha256,
    model_sha256:fields.model_sha256,imatrix_sha256:fields.imatrix_sha256,private_sha256:'0'.repeat(64),
    private_bytes:1024,context:512,target_bytes:cap,temporary_bytes:12288,status:'ready'}
  const plan = {sizing,status:'ready',hash:'1'.repeat(64),original_bytes:checked.weight_bytes,requantize:false,
    build:q.build,temporary_bytes:cap+16384,vault_bytes:checked.target.peak_with_reserve_bytes,shared_volume:true}
  const valid = (patch, check=checked) => conversionReviewMatches({...plan,...patch}, fields, check)
  assert.equal(valid({}),true)
  assert.equal(valid({shared_volume:false,requantize:true}),true)
  // Conversion can have a tighter cap than the earlier archive-only estimate.
  assert.equal(valid({}, {...checked,target:{...checked.target,weight_ceiling_bytes:cap+4096}}),true)
  assert.equal(valid({}, {...checked,target:{...checked.target,weight_ceiling_bytes:cap-1}}),false)
  for (const change of [{sizing:null},{sizing:{...sizing,drive:model}},{sizing:{...sizing,target_bytes:cap-1}},
    {sizing:{...sizing,manifest_sha256:q.signer_sha256}},{status:'no_budget'},{build:'b124'},{build:null},
    {hash:''},{hash:'1'.repeat(63)},{requantize:0},{original_bytes:checked.original_bytes},{shared_volume:null},
    {execution:true},{temporary_bytes:cap+12288},{temporary_bytes:Number.MAX_SAFE_INTEGER},
    {vault_bytes:reserve+cap},{vault_bytes:1.5},{vault_bytes:null}]) assert.equal(valid(change),false)
  const noSpace = {status:'no_space',hash:''}
  assert.equal(valid(noSpace),true)
  assert.equal(valid({...noSpace,status:'no_budget',sizing:{...sizing,target_bytes:cap-1}}),true)
  const blocked = {status:'writer_unqualified',hash:'',temporary_bytes:null,vault_bytes:null,shared_volume:null}
  assert.equal(valid(blocked),true)
  assert.equal(valid({...blocked,status:'ready'}),false)
  assert.equal(valid({...blocked,hash:plan.hash}),false)
  assert.equal(valid({...blocked,build:null}),false)
  const unapproved = {...checked,quantizer:{...q,qualification:'unqualified',build:null}}
  const inactive = {...blocked,status:'unqualified',build:null,sizing:{...sizing,status:'unqualified'}}
  assert.equal(valid(inactive,unapproved),true)
  assert.equal(valid({...inactive,status:'ready',hash:plan.hash},unapproved),false)
  assert.equal(valid({...inactive,build:q.build},unapproved),false)
  assert.equal(valid(inactive),false)
  const receipt = {id:sizing.id,drive,parent:model,model:'0193a000-1111-7000-8000-1111ccdd1237',
    content_id:'2'.repeat(64),sha256:'3'.repeat(64),bytes:cap-1,created:true}
  assert.equal(conversionReceiptMatches(receipt,plan),true)
  assert.equal(conversionReceiptMatches({...receipt,created:false},plan),true)
  assert.equal(conversionReceiptMatches(receipt,{...plan,...blocked}),false)
  assert.equal(conversionReceiptMatches(false,plan),false)
  for (const bad of [{id:model},{drive:model},{parent:drive},{model},{model:sizing.id},{model:'invalid'},
    {content_id:sizing.content_id},{content_id:'bad'},{sha256:fields.model_sha256},{sha256:'bad'},
    {bytes:0},{bytes:cap+1},{bytes:1.5},{created:null},{execution:true}])
    assert.equal(conversionReceiptMatches({...receipt,...bad},plan),false)
})

import { canReopenHub, hubPatterns, hubReviewSummary, hubOmissionPage, savedHubMatches } from '../desktop/sources.mjs'

test('saved Hub summaries disclose only the pinned repository, drive and interrupted job binding', () => {
  const summary = {drive:evidenceVault, job:evidencePin.model, digest:evidenceDigest,
    repo:'synthetic/input', revision:'b'.repeat(40)}
  assert.ok(savedHubMatches(summary))
  for (const bad of [null, false, [], 'synthetic/input', {}, [summary]])
    assert.ok(!savedHubMatches(bad))
  for (const key of Object.keys(summary)) {
    const omitted = {...summary}
    delete omitted[key]
    assert.ok(!savedHubMatches(omitted))
    for (const value of [null, 1, '', [summary[key]], summary[key]+'\n'])
      assert.ok(!savedHubMatches({...summary,[key]:value}),key)
  }
  for (const patch of [{drive:evidenceVault.replace('-7000','-4000')},{job:evidencePin.model.toUpperCase()},
    {digest:'e'.repeat(63)},{digest:'G'.repeat(64)},{revision:'main'},{revision:'A'.repeat(40)},
    {repo:'https://huggingface.co/synthetic/input'},{repo:'synthetic/../input'},{repo:'synthetic/secret?token=x'},
    {repo:'synthetic/\u202einput'},{variant:'archive'},{binding:evidenceDigest},{path:'/private'},{include:''}])
    assert.ok(!savedHubMatches({...summary,...patch}),JSON.stringify(patch))
})

test('restoring a Hub shortcut requires the exact summary and normalized transfer controls', () => {
  const summary = {drive:evidenceVault, job:evidencePin.model, digest:evidenceDigest,
    repo:'synthetic/input', revision:'b'.repeat(40)}
  const row = {...summary,variant:'archive',include:'*.bin\ndocs/**',exclude:'notes/*',
    limit:'5MB/s',between:'13:30-18:15'}
  assert.ok(savedHubMatches(row,summary))
  assert.ok(savedHubMatches({...summary,variant:'archive'},summary))
  assert.ok(savedHubMatches({...summary,variant:'weights/model.gguf',include:'',exclude:''},summary))
  for (const limit of ['1MB/s','10000MB/s'])
    assert.ok(savedHubMatches({...row,limit,between:'23:59-00:00'},summary))
  assert.ok(!savedHubMatches(summary,summary))
  assert.ok(!savedHubMatches(row))
  for (const patch of [{drive:evidenceVault.replace('1234','abcd')},{job:evidencePin.model.replace('5678','cdef')},
    {digest:'f'.repeat(64)},{repo:'synthetic/other'},{revision:'d'.repeat(40)}]) {
    assert.ok(!savedHubMatches({...row,...patch},summary))
    assert.ok(!savedHubMatches(row,{...summary,...patch}))
  }
  for (const key of ['plan_hash','token','use_hf_token','source_url','folder','approval'])
    assert.ok(!savedHubMatches({...row,[key]:'unexpected'},summary))
  const invalid = {
    variant:['','x'.repeat(4097),'model\u202e.gguf'],
    include:[' *.bin','a\n\nb','../file','a\r\nb','a\n'.repeat(32)+'b'],
    exclude:['file ','a\n','a//b','/private','a\\b'],
    limit:['','0MB/s','10001MB/s','1.5MB/s','5Mb/s','5MB/s\n'],
    between:['','00:00-00:00','13:30-13:30','24:00-00:00','12:60-12:00','13:00-25:00','1:00-02:00']
  }
  for (const [key,values] of Object.entries(invalid))
    for (const value of [null, false, 5, [row[key]], ...values])
      assert.ok(!savedHubMatches({...row,[key]:value},summary),key+' '+JSON.stringify(value))
})

test('Hub filters enforce raw UTF-8 and line bounds before trimming or dropping blanks', () => {
  assert.equal(hubPatterns('   \n\t\n'), '')
  assert.equal(hubPatterns('  *.bin \n\n docs/** \n'), '*.bin\ndocs/**')
  assert.equal(hubPatterns('a\n'.repeat(32)), 'a\n'.repeat(31)+'a')
  assert.equal(hubPatterns(' '.repeat(4094)+'é'), 'é')
  for (const bad of [42, null, '\n'.repeat(33), ' '.repeat(4095)+'é', 'é'.repeat(513),
    '../notes','dir//file','a\\b','/root','./name','a\tb','abc\u202e.exe','a\ud800'])
    assert.equal(hubPatterns(bad),null)
})

function hubReviewFixture() {
  const drive = {id:'0193a000-1111-7000-8000-1111ccdd1234',path:'/vault'}
  const request = {drive:drive.id,repo:'sample/model',revision:'1'.repeat(40),variant:'archive',
    include:'*.bin\n*.txt',exclude:'note*.txt',limit:'1MB/s',between:'10:00-13:00'}
  const {repo,revision,variant,limit,between} = request
  const input = {action:'hub',name:'model',repo,revision,variant,limit,between,include:['*.bin','*.txt'],exclude:['note*.txt']}
  const excluded = Array.from({length:17},(_,i)=>['note'+i+'.txt',2,'excluded'])
  excluded.push(['other',0,'unselected'])
  const selected = [{path:'model.bin',size:8,algorithm:'sha256',hash:'1'.repeat(64)}]
  const files = [...selected,...excluded.map(([path,size])=>({path,size}))]
  const remote = {revision,source_url:'https://huggingface.co/'+repo+'/tree/'+revision,selected,excluded,
    licence_review:{summary:'unknown'},missing:[],bytes:8}
  const plan = {version:1,caller:'desktop',vault_id:drive.id,plan_id:drive.id.replace('1234','abcd'),
    plan_hash:'a'.repeat(64),input,destination:drive.path,remote,copy_bytes:8,download_bytes:8,files:[],
    network:true,execution:false,permanent:false,offline:false,disclosure:false,trust_change:false,effect:'costly'}
  return {drive, request, plan, input, remote, selected, excluded, files}
}

test('only an interrupted Hub download can reopen its local selection on the same active drive', () => {
  const {drive, request, plan, input, remote, files} = hubReviewFixture()
  const fields = {...request, name:input.name}
  const reopen = (patch = {}, selected = fields) =>
    canReopenHub({...plan,...patch},selected,drive,files,drive,false,'CANCELLED')
  assert.equal(reopen(),true)
  assert.equal(canReopenHub(plan,fields,drive,files,drive,false,'TRANSFER_PAUSED'),true)
  assert.equal(canReopenHub(plan,fields,drive,files,drive,true,'TRANSFER_PAUSED'),false)
  // Reopening the form cannot renew this plan or approve a transfer.
  assert.equal(reopen({created_at:1,expires_at:1801}),true)
  for (const error of [null,undefined,'cancelled','PLAN_CHANGED','CHECK_INCOMPLETE','SOURCE_UNAVAILABLE',
    {error:'CANCELLED'}])
    assert.equal(canReopenHub(plan,fields,drive,files,drive,false,error),false)
  for (const active of [null,undefined,{...drive},{...drive,path:'/other'}])
    assert.equal(canReopenHub(plan,fields,drive,files,active,false,'CANCELLED'),false)
  for (const offline of [true,null,undefined,0])
    assert.equal(canReopenHub(plan,fields,drive,files,drive,offline,'CANCELLED'),false)
  for (const patch of [{include:undefined},{exclude:'other'},{limit:'5MB/s'},{between:undefined},
    {revision:'2'.repeat(40)},{variant:'original'},{repo:'other/model'},{drive:plan.plan_id}])
    assert.equal(reopen({}, {...fields,...patch}),false)
  const reuse = {remote:{...remote,reuse:{model_id:plan.plan_id}},copy_bytes:0,download_bytes:0}
  assert.ok(hubReviewSummary({...plan,...reuse},fields,drive,files))
  for (const patch of [reuse,{remote:{...remote,reuse:null}},{remote:null},{input:{...input,action:'web'}},
    {input:{...input,use_hf_token:true}},{destination:'/other'},{execution:true}])
    assert.equal(reopen(patch),false)
  assert.equal(reopen({},null),false)
  assert.equal(canReopenHub(plan,fields,drive,files.slice(1),drive,false,'CANCELLED'),false)
})

test('Hub review covers the pinned inventory once and binds drive, filters, schedule and byte totals', () => {
  const {drive, request, plan, input, remote, selected, excluded, files} = hubReviewFixture()
  const check = patch => hubReviewSummary({...plan,...patch},request,drive,files)
  assert.deepEqual(check({}),{count:18,bytes:34,groups:[{reason:'excluded',count:17,bytes:34},
    {reason:'unselected',count:1,bytes:0}]})
  assert.deepEqual(hubOmissionPage(excluded,0),excluded.slice(0,16))
  assert.deepEqual(hubOmissionPage(excluded,1),excluded.slice(16))
  for (const patch of [{destination:'/elsewhere'},{vault_id:plan.plan_id},{execution:true},{copy_bytes:0},
    {input:{...input,include:[]}},{input:{...input,exclude:['other']}},{input:{...input,variant:'gguf'}},
    {input:{...input,between:undefined}},{input:{...input,revision:'main'}},{remote:{...remote,bytes:7}},
    {input:{...input,use_hf_token:true}},{remote:{...remote,selected:[{...selected[0],hash:'bad'}]}},
    ...[[],null,[null],excluded.slice(1),...['unknown','__proto__'].map(reason=>[['note0.txt',2,reason],...excluded.slice(1)]),
      [['note0.txt',1,'excluded'],...excluded.slice(1)],[...excluded,excluded[0]],[...excluded,['model.bin',8,'excluded']]]
      .map(excluded=>({remote:{...remote,excluded}}))])
    assert.equal(check(patch),null)
  const plain = {...plan,input:{...input,include:[],exclude:[]},remote:{...remote,excluded:[]}}
  assert.deepEqual(hubReviewSummary(plain,{...request,include:undefined,exclude:undefined},drive,selected),
    {count:0,bytes:0,groups:[]})
})

import { drillFollowups } from '../desktop/readiness.mjs'

test('drill follow-ups keep copies separate and reject stale or ambiguous identities', () => {
  const a = {id:evidencePin.model, content_id:evidencePin.content, location:'a/one', confirmed:true}
  const b = {...a,id:a.id.replace('5678','6789'),location:'a/two',confirmed:false}
  const row = {model_id:a.id,status:'missing_runtime',execution:false,history:false}
  const other = {...row,model_id:b.id,status:'identity_unconfirmed'}
  const links = (outcomes = [row,other], models = [a,b]) => drillFollowups(outcomes, models)
  assert.deepEqual(links().get(a.id), {action:'runCheck',model:a})
  assert.deepEqual(links().get(b.id), {action:'adoptRecords',model:b})
  for (const [status,action] of Object.entries({
    missing_runtime:'runCheck',runtime_checks_pending:'runCheck',runtime_verification_failed:'runtimeInventory',
    too_large:'memoryFit',unsupported:'memoryFit',failed_verification:'openSaved',
    archive_only:'openSaved',incomplete:'openSaved'
  })) assert.equal(links([{...row,status}]).get(a.id)?.action,action)
  for (const patch of [{status:'identity_unconfirmed'}, {status:'unknown'}, {status:'constructor'},
      {execution:true}, {history:true}, {model_id:''}, {model_id:'changed'}])
    assert.equal(links([{...row,...patch}]).size,0)
  for (const patch of [{confirmed:false},{confirmed:1},{content_id:''},{location:''}])
    assert.equal(links([row],[{...a,...patch}]).size,0)
  assert.equal(links([row,row,other]).size,1)
  assert.equal(links([row,other],[b,a,a]).size,1)
  assert.equal(links([row,other],[b]).get(b.id)?.model,b)
  assert.equal(links([row],[b]).size,0)
  assert.equal(links([{...other,status:'failed_verification'}],[b]).get(b.id)?.action,'openSaved')
})

import {archiveChatCopies, providerFromReadiness, sameProviderInputs} from '../desktop/run-check.mjs'
import {shorterChatContext} from '../desktop/readiness.mjs'
import {providerFitHint} from '../desktop/run-check.mjs'

test('an over-budget provider check carries only the chosen app, mode and requested context', () => {
  const fields={drive:evidenceVault,model:evidencePin.model,context:'8192',engine:'ollama',mode:'copy',
    index:'2',address:'private',confirmation:'never'}
  const report={model_id:fields.model,status:'too_large',execution:false,history:false,provider:null}
  const result={vault_id:fields.drive,report,engine:'ollama',mode:'copy',index:'2'}
  const selected={id:fields.model,confirmed:true}
  const hint=(extra={},f=fields,m=selected)=>providerFitHint({...result,...extra},f,m)
  assert.deepEqual(hint(),{context:8192,provider:{engine:'ollama',mode:'copy'}})
  const lm={engine:'lmstudio',mode:'connected'}
  assert.deepEqual(hint(lm,{...fields,...lm,context:undefined}),{context:undefined,provider:lm})
  for(const change of [{status:'archive_only'},{status:'unsupported'},{model_id:fields.drive},{execution:true},
    {history:true},{provider:{}},{inputs:{}}])assert.equal(hint({report:{...report,...change}}),null)
  for(const context of ['0',0,'512 ','0512','4294967296',null])assert.equal(hint({},{...fields,context}),null)
  assert.equal(hint({inquiry:{}}),null)
  assert.equal(hint({vault_id:fields.model}),null)
  assert.equal(hint({},fields,{...selected,confirmed:false}),null)
})

test('a shorter context opens only a new check of the same declared chat copy on this computer', () => {
  const model={id:evidencePin.model,confirmed:true}, fields={model:model.id,context:'8192'}
  const estimate={rating:'too_large',context:8192,shorter_context:512,qualified:false,
    kv_bytes:16384,shortfall_bytes:2048}
  const row={model_id:model.id,weight_files:1,chat_input:'declared',estimate}
  const check=(r=row,extra={},f=fields,m=model)=>shorterChatContext({
    hypothetical:false,measured:false,estimates:[r],...extra},r,f,m)
  assert.equal(check(),512)
  assert.equal(check(row,{},{model:model.id}),512)
  assert.equal(check({...row,weight_files:2}),512)
  for(const change of [{context:4096},{qualified:true},{rating:'system'},{kv_bytes:null},{shortfall_bytes:0},
    ...[null,-1,0,0.5,'512',8192,8193].map(shorter_context=>({shorter_context}))])
    assert.equal(check({...row,estimate:{...estimate,...change}}),null)
  for(const change of [{model_id:evidenceVault},{weight_files:0},{context_exceeded:{}},{estimate:null},
    ...['unconfirmed','archive_only','incomplete'].map(chat_input=>({chat_input}))])
    assert.equal(check({...row,...change}),null)
  for(const change of [{hypothetical:true},{measured:true},{supplied_device:'GPU'},{estimates:[row,row]}])
    assert.equal(check(row,change),null)
  assert.equal(check(row,{},{...fields,on:'32GB Mac'}),null)
  assert.equal(check(row,{},fields,{...model,confirmed:false}),null)
})

test('archive readiness only offers distinct confirmed chat copies from this exact group and vault', () => {
  const drive = evidenceVault, model = evidencePin.model
  const original = {id:model, content_id:evidenceDigest, name:'sample', location:'sample/archive', confirmed:true}
  const other = {...original,id:model.replace('5678','5679'),location:'sample/chat'}
  const third = {...original,id:model.replace('5678','567a'),location:'sample/another'}
  const result = {vault_id:drive,report:{model_id:model,status:'archive_only',execution:false,history:false}}
  const fields = {drive,model,context:512}
  const ready = {purpose:'ready',incomplete_chat:false}
  const evidence = {[model]:{purpose:'archive'},[other.id]:ready,[third.id]:ready}
  const library = {id:drive,models:[original,other,third],evidence}
  const choices = (patch={},data=result,selection=fields,source=original) =>
    archiveChatCopies(data,selection,source,{...library,...patch}).map(row => row.id)
  assert.deepEqual(choices(),[other.id,third.id])
  assert.deepEqual(choices({models:[original]}),[])
  assert.deepEqual(choices({models:[other]}),[])
  assert.deepEqual(choices({models:[original,other,{...third,id:other.id}]}),[])
  assert.deepEqual(choices({models:[original,other,{...third,location:other.location}]}),[])
  for (const change of [{confirmed:false},{content_id:'f'.repeat(64)},{id:'wrong'}])
    assert.deepEqual(choices({models:[original,{...other,...change}]}),[])
  for (const row of [null,{purpose:'archive'},{purpose:'ready'},{...ready,incomplete_chat:true}])
    assert.deepEqual(choices({evidence:{...evidence,[other.id]:row}}),[third.id])
  assert.deepEqual(choices({id:other.id}),[])
  assert.deepEqual(choices({evidence:{}}),[])
  assert.deepEqual(choices({},result,{...fields,context:2**32}),[])
  for (const change of [{confirmed:false},{location:'elsewhere'},{content_id:'a'.repeat(63)}])
    assert.deepEqual(choices({},result,fields,{...original,...change}),[])
  for (const change of [{model_id:other.id},{status:'too_large'},{execution:true},{history:true},{provider:null}])
    assert.deepEqual(choices({},{...result,report:{...result.report,...change}}),[])
})

test('verified inventory without private chat approval offers a separate local provider check', () => {
  const drive='0193a000-1111-7000-8000-1111ccdd1234', model='0193a000-1111-7000-8000-1111ccdd5678'
  const selected={id:model,confirmed:true}
  const version='v1.2.3', signer='a'.repeat(64), key='ed25519:'+'A'.repeat(43)+'='
  const fields={drive,model,context:512,key,version,signer}
  const inputs={context:512,weight_files:1,weight_bytes:42,inputs_sha256:'b'.repeat(64),template_sha256:signer}
  const capabilities={chat:false,comparison:false,codex:false,claude_code:false}
  const runtime={version,target:'macos-arm64-metal',signer,commit:'e'.repeat(40),pinned:true,
    cache_verified:true,cache_copy_bytes:0,cache_peak_bytes:0,cache_space_sufficient:true,session_peak_bytes:4096,
    local_space_sufficient:true,manifest_sha256:'c'.repeat(64),source_manifest_sha256:signer,server_sha256:signer,
    code_bytes:100,library_count:3,required_library_count:2,generated_text:false,
    launch_authorized:false,loader_verified:false,qualification:'unqualified',capabilities}
  const report={model_id:model,status:'runtime_checks_pending',execution:false,history:false,inputs,runtime}
  const result={vault_id:drive,report}
  const check=(changes={},selection={},copy=selected)=>providerFromReadiness(
    {...result,report:{...report,...changes}}, {...fields,...selection}, copy)
  for(const field of [{key:undefined},{key:''},{key:'malformed'},{signer:'f'.repeat(64)},{version:'v1.2.4'},
    {version:undefined},{model:drive},{context:513}]) assert.equal(check({},field),null)
  for(const change of [{runtime:null},{history:true},{execution:true},{provider:{}},{inputs:{...inputs,weight_files:2}},
    {runtime:{...runtime,qualification:'mismatch'}},
    {runtime:{...runtime,capabilities:{...capabilities,chat:'false'}}},
    {runtime:{...runtime,qualification:'matched',capabilities:{...capabilities,chat:true}}},
    {runtime:{...runtime,manifest_sha256:'bad'}}]) assert.equal(check(change),null)
  assert.equal(check({},{},{...selected,confirmed:false}),null)
  const missing={model_id:model,status:'missing_runtime',execution:false,history:false,inputs}
  const handoff=providerFromReadiness({...result,report:missing},fields,selected)
  assert.deepEqual(handoff,{drive,model,...inputs})
  for(const qualification of ['unqualified','matched']) {
    const candidate={...report,runtime:{...runtime,qualification}}
    assert.ok(runMatches({...result,report:candidate},fields))
    assert.deepEqual(check(candidate),handoff)
  }
})

test('local chat setup carries only the checked single weight and context, never prior authority', () => {
  const drive='0193a000-1111-7000-8000-1111ccdd1234'
  const model='0193a000-1111-7000-8000-1111ccdd5678'
  const selected={id:model,confirmed:true}
  const fields={drive,model,context:512,key:'unforwarded-key',signer:'unforwarded-signer',version:'v1.2.3'}
  const inputs={context:512,weight_files:1,weight_bytes:42,inputs_sha256:'a'.repeat(64),template_sha256:'b'.repeat(64)}
  const report={model_id:model,status:'missing_runtime',inputs,execution:false,history:false}
  const result={vault_id:drive,report}
  const check=(r=result,f=fields,m=selected)=>providerFromReadiness(r,f,m)
  const bound=check()
  assert.deepEqual(bound,{drive,model,...inputs})
  for (const provider of [{engine:'ollama',mode:'copy'},{engine:'lmstudio',mode:'connected'},
    {engine:'lmstudio',mode:'copy'}]) {
    assert.deepEqual(check(result,{...fields,provider}),{...bound,...provider})
    assert.deepEqual(check(result,{...fields,context:undefined,provider}),{...bound,...provider})
  }
  for(const provider of [null,{},'ollama',{engine:'ollama',mode:'connected'},
    {engine:'other',mode:'copy'},{engine:'lmstudio',mode:'copy',index:'0'},
    {engine:'lmstudio',mode:'connected',context:'8192'}])
    assert.equal(check(result,{...fields,provider}),null)
  assert.ok(sameProviderInputs(bound,fields,inputs))
  assert.ok(sameProviderInputs(bound,{drive,model},{...inputs,context:1024}))
  assert.ok(!sameProviderInputs(bound,{drive,model},{...inputs,context:0}))
  assert.ok(sameProviderInputs(bound,{drive,model,context:'1024'},{...inputs,context:1024}))
  for(const change of [{model:drive},{drive:model},{context:1024}])
    assert.ok(!sameProviderInputs(bound,{...fields,...change},inputs))
  for(const change of [{weight_files:2},{weight_bytes:43},{inputs_sha256:'c'.repeat(64)},
    {template_sha256:'a'.repeat(64)},{context:2048}])
    assert.ok(!sameProviderInputs(bound,fields,{...inputs,...change}))
  for(const change of [{confirmed:false},{id:drive}])
    assert.equal(check(result,fields,{...selected,...change}),null)
  for(const change of [{execution:true},{history:true},{model_id:drive},{status:'unsupported'},
    {status:'archive_only'},{status:'incomplete'},{status:'too_large'},{status:'runtime_checks_pending'},
    {provider:null},{inputs:{...inputs,weight_files:2}},{inputs:{...inputs,context:4294967296}}])
    assert.equal(check({...result,report:{...report,...change}}),null)
  for(const change of [{vault_id:model},{inquiry:{}},{engine:'ollama'},{index:'0'}])
    assert.equal(check({...result,...change}),null)
  assert.equal(check(result,{...fields,context:511}),null)
  assert.equal(check(result,{...fields,context:undefined}).context,512)
})

import {localLibraryPage} from '../desktop/library.mjs'

test('local library search keeps original selection indices and recognizes exact receipt tags', () => {
  const tag = 'reliquary/' + evidenceVault
  const item = 'manifests/registry.ollama.ai/' + tag + '/latest'
  const rows = [item + '-fake', item, item.replace('.ai/', '.example/'), item.replace('/latest','/v2')]
    .map(item => ({source:'ollama', folder:'/private/' + tag, item, verified:false}))
  const snapshot = structuredClone(rows)
  for (const term of [tag, ' '+tag.toUpperCase()+':latest ']) {
    assert.deepEqual(localLibraryPage(rows,term),{total:1,items:[{index:1,tag:tag+':latest'}]})
  }
  assert.deepEqual(localLibraryPage(rows,'registry.ollama.example').items,[{index:2,tag:null}])
  assert.equal(localLibraryPage(rows,'missing').total,0)
  assert.equal(localLibraryPage(rows,'').total,4)
  assert.deepEqual(rows,snapshot)
})

test('model library pages stay bounded and filter by local folder or snapshot', () => {
  const rows=Array.from({length:65},(_,i)=>({source:'lmstudio',folder:'/模型/Studio/MODEL-'+i,item:null}))
  assert.equal(localLibraryPage(rows,'模型/studio').total,65)
  assert.deepEqual(localLibraryPage(rows,'model-64').items,[{index:64,tag:null}])
  assert.equal(localLibraryPage(rows,'').items.length,32)
  assert.equal(localLibraryPage(rows,'',1).items[0].index,32)
  assert.deepEqual(localLibraryPage(rows,'',2).items,[{index:64,tag:null}])
  assert.deepEqual(localLibraryPage(rows,'',3).items,[])
  const cache=[{source:'hf_cache',folder:'/hub/models--publisher--name/snapshots/'+ 'f'.repeat(40),item:null}]
  assert.equal(localLibraryPage(cache,'publisher').total,1)
  assert.equal(localLibraryPage(cache,'f'.repeat(40)).total,1)
})

import { initialOption, modelOptions } from '../desktop/library.mjs'
import { starterModels } from '../desktop/sources.mjs'

test('local Browse matches pinned filenames, formats and common variant spellings only', () => {
  const all = starterModels()
  const repos = query => starterModels(query).map(m => m.repo)
  const ggufs = all.filter(m => m.repo.endsWith('-GGUF'))
  assert.deepEqual(starterModels('   '), all)
  for (const query of ['GGUF', '.gguf'])
    assert.deepEqual(starterModels(query), ggufs)
  for (const row of all.filter(m => m.file))
    assert.deepEqual(starterModels(row.file.toUpperCase()), [row])
  assert.deepEqual(repos('qwen-3.5 gguf q4km'), ['unsloth/Qwen3.5-2B-GGUF'])
  assert.deepEqual(repos('DeepSeekR1 Q4-K-M'), ['unsloth/DeepSeek-R1-Distill-Qwen-1.5B-GGUF'])
  assert.deepEqual(repos('Qwen 2.5 0.5B q4_k_m'), ['Qwen/Qwen2.5-0.5B-Instruct-GGUF'])
  assert.deepEqual(repos('SmolLM2 Q8-0'), ['bartowski/SmolLM2-135M-Instruct-GGUF'])
  assert.deepEqual(starterModels('raisonnement', {reasonUse:'Raisonnement'}), starterModels('DeepSeek'))
  for (const query of ['DeepSeek Q8_0', 'Qwen3.5-2B-Q5_K_M.gguf', 'SmolLM2 GGUF safetensors', '___'])
    assert.deepEqual(starterModels(query), [])
})

test('small chat cards select only the exact file from the tested revision', () => {
  for (const [repo, revision, file] of [
    ['unsloth/Qwen3.5-2B-GGUF', 'f6d5376be1edb4d416d56da11e5397a961aca8ae',
      'Qwen3.5-2B-Q4_K_M.gguf'],
    ['Qwen/Qwen2.5-0.5B-Instruct-GGUF', '9217f5db79a29953eb74d5343926648285ec7e67',
      'qwen2.5-0.5b-instruct-q4_k_m.gguf'],
    ['bartowski/SmolLM2-135M-Instruct-GGUF', '09816acd5d99df7be770d85ea30822623dab342c',
      'SmolLM2-135M-Instruct-Q8_0.gguf'],
    ['unsloth/DeepSeek-R1-Distill-Qwen-1.5B-GGUF', '3cb4d15544a2a5e07439592b9a0965b6445fbd34',
      'DeepSeek-R1-Distill-Qwen-1.5B-Q4_K_M.gguf'],
  ]) {
    const matches = starterModels().filter(entry => entry.repo === repo)
    assert.equal(matches.length, 1)
    const entry = matches[0]
    assert.equal(entry.revision, revision)
    assert.equal(entry.file, file)
    const similar = {role:'weights',path:'other/'+file,size:9}
    const select = rows => initialOption(modelOptions(rows),entry.file,entry.preferred)
    assert.equal(select([similar]),undefined)
    assert.equal(select([similar,{...similar,path:file,size:10}]).value,file)
  }
})

import { providerHintOrder, providerHintSelection } from '../desktop/library.mjs'

test('provider hints promote exact unverified receipt rows without replacing worker indices', () => {
  const prefix = 'manifests/registry.ollama.ai/reliquary/'
  const rows = Array.from({length:40}, (_,index) => ({
    source:'ollama', folder:'/models', verified:false,
    item:prefix+evidenceVault.slice(0,-2)+String(index).padStart(2,'0')+'/latest',
  }))
  const fields = {drive:evidenceVault,model:evidencePin.model}
  const reply = {...fields,count:40,indices:[2,39],partial:false}
  const order = providerHintOrder(reply,fields,rows)
  assert.deepEqual(order.slice(0,4),[2,39,0,1])
  assert.equal(new Set(order).size,40)
  const page = localLibraryPage(rows,'',0,order)
  assert.deepEqual(page.items.slice(0,2).map(i=>i.index),[2,39])
  assert.equal(localLibraryPage(rows,'39/latest',0,order).items[0].index,39)
  assert.equal(localLibraryPage(rows,'',1,order).items.at(-1).index,38)
  for (const patch of [{model:'other'},{drive:'other'},{count:39},{indices:[39,2]},
    {indices:[2,2]},{indices:['2']},{indices:[40]},{indices:null},{partial:1},{verified:true}]) {
    assert.equal(providerHintOrder({...reply,...patch},fields,rows),null)
  }
  for (const patch of [{verified:true},{item:'manifests/other/latest'},{source:'lmstudio'}]) {
    const changed = rows.with(2,{...rows[2],...patch})
    assert.equal(providerHintOrder(reply,fields,changed),null)
  }
})


test('a requested Ollama comparison needs a single complete receipt hint and preserves the worker index', () => {
  const fields = {drive:evidenceVault, model:evidencePin.model, engine:'ollama', mode:'copy'}
  const rows = [evidenceVault,evidencePin.model].map(id => ({
    source:'ollama', folder:'/models', verified:false, item:'manifests/registry.ollama.ai/reliquary/'+id+'/latest'
  }))
  const data = {candidates:rows, unavailable:[]}
  const hint = {drive:fields.drive, model:fields.model, count:2, indices:[1], partial:false}
  const select = (patch={}, library=data, request=fields) =>
    providerHintSelection({...hint,...patch}, request, library)
  const lookup = ollamaCopyLookup({vault_id:fields.drive,engine:'ollama',mode:'copy',index:null,
    report:{model_id:fields.model,inputs:{weight_files:1,context:512},
      provider:{engine:'ollama',weight_match:null,import_approved:false}}},fields)
  assert.deepEqual(lookup,{...fields,context:'512'})
  assert.equal(select({},data,lookup),'1')
  for (const patch of [{indices:[]},{indices:[0,1]},{partial:true}])
    assert.equal(select(patch,data,lookup),null)
  assert.equal(select({}, {...data,unavailable:['incomplete']},lookup),null)
  assert.equal(select(), '1')
  assert.equal(select({indices:[0]}), '0')
  for (const patch of [{partial:true},{indices:[]},{indices:[0,1]},{indices:[1,1]},{indices:[2]},
    {count:1},{model:evidenceVault},{drive:evidencePin.model}]) assert.equal(select(patch), null)
  assert.equal(select({}, {...data,unavailable:['unreadable']}), null)
  for (const patch of [{mode:'connected'}, {engine:'lmstudio'}, {index:'0'}])
    assert.equal(select({},data,{...fields,...patch}),null)
  for (const patch of [{source:'lmstudio'},{folder:'/other'},{verified:true},{item:'unrecognized'}])
    assert.equal(select({}, {...data,candidates:[rows[0],{...rows[1],...patch}]}),null)
})

import { editionPins, editionChoices } from '../desktop/sources.mjs'
import { familyReviewMatches } from '../desktop/library.mjs'

test('edition comparison binds both publisher revisions, exact choices and ordered receipts', () => {
  const d = {id:'0193a000-1111-7000-8000-1111ccdd1234',path:'/test'}
  const catalogFile = readFileSync(new URL('../data/models.toml', import.meta.url),'utf8')
  const cards = starterModels().filter(m => editionPins(m))
  assert.equal(cards.length,4)
  for (const card of cards) {
    const pin = editionPins(card)
    const row = catalogFile.split('[[models]]').find(s => s.includes('alias = "'+pin.alias+'"'))
    for (const [key,value] of Object.entries({repo:card.repo,revision:card.revision,original:pin.original,
      original_revision:pin.revision,maker:pin.maker})) assert.ok(row.includes(key+' = "'+value+'"'))
    const vision = pin.alias === 'smolvlm'
    const choices = [card,{repo:pin.original,revision:pin.revision}].map(({repo,revision}) => ({
      repo,revision,creator:pin.maker,uploader:repo.split('/')[0],restricted:false,bytes:10,
      unofficial:repo.split('/')[0]!==pin.maker,licence:'custom',licence_review:{summary:'check'}}))
    const info = {family:{alias:pin.alias,both_bytes:20,images_extra_bytes:vision?2:null},choices}
    assert.equal(editionChoices(card,{...info,choices:[...choices].reverse()}),null)
    assert.equal(editionChoices(card,{...info,family:{...info.family,both_bytes:19}}),null)
    const options = editionChoices(card,info)
    assert.deepEqual(options.map(o=>o.variant),vision?['chat','images','original','both']:['chat','original','both'])
    for (const family of options) {
      const {alias,variant,models} = family
      const file = (role,path,size) => ({role,path,size,algorithm:'sha256',hash:'a'.repeat(64)})
      const items = models.map(m=>({...m,missing:[],source_url:'https://huggingface.co/'+m.repo+'/tree/'+m.revision,
        variant:m.repo===card.repo?'gguf':'original',selected:[file('weights',m.repo===card.repo?pin.file:'model.safetensors',10),
          ...(variant==='images'?[file('projector',pin.projector,2)]:[])]}))
      const p = {version:1,plan_id:d.id.replace('1234','bbbb'),plan_hash:'c'.repeat(64),caller:'desktop',
        effect:'costly',destination:d.path,vault_id:d.id,input:{action:'family',alias,variant},network:true,
        offline:false,execution:false,disclosure:false,trust_change:false,permanent:false,pack_items:items,
        copy_bytes:family.bytes,download_bytes:family.bytes,peak_bytes:500,free_bytes:1000}
      assert.ok(familyReviewMatches(p,d,family))
      for(const patch of [{execution:true},{input:{...p.input,alias:'other'}},{input:{...p.input,token:true}},
        {peak_bytes:undefined},{peak_bytes:-1},{free_bytes:1.5},{free_bytes:null},
        {download_bytes:0},{pack_items:items.slice(1)},{remote:{}},{destination:'/changed'}])
        assert.ok(!familyReviewMatches({...p,...patch},d,family))
      for(const patch of [{revision:'f'.repeat(40)},{bytes:0},{licence:'other'},{selected:[]},{uploader:'other'},
        {source_url:'https://example.org'},{reuse:{model_id:d.id}}])
        assert.ok(!familyReviewMatches({...p,pack_items:[{...items[0],...patch},...items.slice(1)]},d,family))
      const out = {vault_id:d.id,operation_id:p.plan_id,model_id:null,reused_bytes:0,
        model_ids:models.map((_,i)=>d.id.replace('1234',i?'dddd':'eeee'))}
      assert.ok(packReceiptMatches(out,p,d,models,family))
      assert.ok(!packReceiptMatches({...out,model_ids:[]},p,d,models,family))
      assert.ok(!packReceiptMatches(out,p,d,models))
    }
  }
})
