'use strict';
const query = new URLSearchParams(location.search);
let app = query.get('app') === 'admin' ? 'admin' : 'sign';
const embedded = query.get('embed') === '1';
const root = document.getElementById('workspace-app');
const esc = value => String(value).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
// Original first-party geometric SVGs, retained from the direction studies.
const paths = {
 document:'<path d="M6 3h8l4 4v14H6zM14 3v5h4M9 12h6M9 16h6"/>',
 prepare:'<circle cx="9" cy="8" r="3"/><path d="M3 20v-2a6 6 0 0 1 12 0v2M16 5a3 3 0 0 1 0 6M18 14a5 5 0 0 1 3 4v2"/>',
 fields:'<path d="M4 4h7v7H4zM14 4h6v7h-6zM4 14h7v6H4zM14 14h6v6h-6z"/>',
 review:'<path d="M7 3h10v3h3v15H4V6h3zM8 13l3 3 5-6"/>',
 task:'<rect x="5" y="3" width="14" height="18" rx="1"/><path d="M8 8h8M8 12h8M8 16h5"/>',
 navigate:'<path d="M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01"/>',
 evidence:'<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7h.01"/>',
 tools:'<path d="M3 7h18M7 3v8M3 17h18M16 13v8"/>',
 signing:'<path d="m4 20 4-1L20 7l-4-4L4 15zM13 6l4 4M3 21h18"/>',
 sharing:'<rect x="4" y="10" width="16" height="11" rx="1"/><path d="M8 10V7a4 4 0 0 1 8 0v3M12 14v3"/>',
 mail:'<rect x="3" y="5" width="18" height="14" rx="1"/><path d="m3 6 9 7 9-7"/>',
 more:'<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>',
 start:'<path d="m14 6-6 6 6 6"/>', end:'<path d="m10 6 6 6-6 6"/>'
};
const icon = (name, cls='icon') => '<svg class="'+cls+'" viewBox="0 0 24 24" aria-hidden="true" focusable="false">'+(paths[name] || paths.evidence)+'</svg>';
const button = (label, action, cls='', attrs='') => '<button type="button" data-action="'+action+'" class="'+cls+'" '+attrs+'>'+label+'</button>';
const primary = (label, action, attrs='') => button(label,action,'primary',attrs);
const textAction = (label, action, attrs='') => button(label,action,'text-action',attrs);
const iconButton = (name,label,action,attrs='') => button(icon(name),action,'icon-button','aria-label="'+esc(label)+'" title="'+esc(label)+'" '+attrs);
const narrow = () => matchMedia('(max-width:720px)').matches;
const limit = 'Preview metadata only — PDF rendering is not available in this build';
const footer = () => '<footer class="study-foot">Design study · in-memory examples · no files saved, uploaded or sent.</footer>';
const identity = product => '<div class="identity">Linchpin<small>'+product+'</small></div>';
const defaultSign = () => ({
 fileOpen:true, surface:'prepare', step:'recipients', recipients:[{id:1,name:'Example signer'}],
 fields:[{id:1,kind:'Signature',recipient:null,page:1}], nameBuffer:'', message:'', destination:'', kind:'Signature',
 snapshot:null, saveFailed:false, resumeChoice:false, confirmClose:false, error:'', startOpen:true, endOpen:true,
 disclosures:{message:false,destination:false}, version:0
});
const defaultAdmin = () => ({task:'System & backups',surface:'task',check:'not-checked',attempts:0,fixture:true,evidenceOpen:false});
let sign = defaultSign();
let admin = defaultAdmin();
const tasks = ['Set up your firm','People & access','Signing setup','Secure sharing','Email delivery','Activity & audit','System & backups'];
const taskGlyphs = ['task','prepare','signing','sharing','mail','review','tools'];
function unassigned(){return sign.fields.filter(field => !sign.recipients.some(person => person.id === field.recipient));}
function changed(){
 const hadReview=!!sign.snapshot; sign.version++; sign.snapshot=null; sign.error='';
 if(hadReview)document.getElementById('announcement').textContent='Changes require a new review.';
 const status = root.querySelector('.local-header .status');
 if(status && app==='sign') status.textContent=signStatus();
}
function signStatus(){
 if(!sign.fileOpen) return 'Local preparation';
 if(sign.saveFailed) return 'Changes need recovery';
 if(sign.resumeChoice) return 'Choose how to continue';
 if(sign.snapshot) return 'Reviewed in this study · not sent';
 return 'Local preparation · not sent';
}
function menu(){
 if(!sign.fileOpen || sign.resumeChoice || sign.confirmClose)return '';
 return '<details class="menu"><summary aria-label="Document actions" title="Document actions">'+icon('more')+'</summary><div class="menu-content">'+
 (sign.fileOpen?button('Close document','close-document') : button('Use example PDF','use-example'))+'</div></details>';
}
function signPrimary(){
 if(sign.saveFailed || sign.resumeChoice || sign.confirmClose) return '';
 if(!sign.fileOpen) return '';
 if(sign.surface==='review' && sign.snapshot) return textAction('Back to preparation','prepare-recipients');
 if(narrow() && sign.surface==='document') return textAction('Prepare request','prepare-recipients');
 if(narrow() && sign.surface==='prepare' && sign.step==='recipients') return primary('Next: fields','prepare-fields');
 return primary('Review draft','review-draft');
}
function signHeader(){
 return '<header class="local-header"><div class="grow"><span class="mobile-identity">Linchpin Sign</span><h1 class="file-name">'+
 (sign.fileOpen?'Service agreement.pdf':'No document')+'</h1><p class="status">'+signStatus()+'</p></div><div class="header-actions">'+signPrimary()+menu()+'</div></header>';
}
function recovery(){
 if(sign.saveFailed) return '<section class="save-alert" role="alert"><p>Changes could not be saved. Your edits are still here. Retry before closing.</p>'+primary('Retry save','retry-save','id="retry-save"')+'</section>';
 if(sign.error) return '<p class="inline-error" role="alert">'+esc(sign.error)+'</p>';
 return '';
}
function dock(){
 if(app==='sign' && (!sign.fileOpen || sign.resumeChoice || sign.confirmClose)) return '';
 const items = app==='sign' ? [['prepare','Prepare','prepare'],['document','Document','document'],['review','Review','review']] : [['task','Task','task'],['navigate','Navigate','navigate'],['evidence','Evidence','evidence']];
 const selected=app==='sign'?sign.surface:admin.surface;
 return '<nav class="dock" aria-label="Workspace destinations">'+items.map(([key,label,glyph])=>button(icon(glyph)+'<span>'+label+'</span>','surface:'+key,'','aria-label="'+label+'" title="'+label+'" aria-pressed="'+(selected===key)+'"')).join('')+'</nav>';
}
function workflowTabs(){
 return '<nav class="workflow-tabs" aria-label="Preparation sections">'+[['recipients','Recipients'],['fields','Fields']].map(([key,label])=>button(label,'prepare-'+key,'','id="prepare-tab-'+key+'" aria-pressed="'+(sign.step===key)+'"')).join('')+'</nav>';
}
function recipientForm(title=true){
 return (title?'<h2 id="content-heading" tabindex="-1">Recipients</h2>':'<h1 class="sr-only" id="content-heading" tabindex="-1">Recipients</h1>')+
 sign.recipients.map((person,index)=>'<div class="person"><span class="number">'+String(index+1).padStart(2,'0')+'</span><div><p class="name">'+esc(person.name)+'</p><p class="assignment-count">'+sign.fields.filter(f=>f.recipient===person.id).length+' fields assigned</p></div></div>').join('')+
 '<form id="recipient-form"><div class="field"><label for="recipient-name">Recipient name</label><input id="recipient-name" name="recipient" autocomplete="off" placeholder="Add a person" value="'+esc(sign.nameBuffer)+'"></div><button class="text-action" type="submit">Add recipient</button></form>'+
 '<details class="disclosure" data-disclosure="message" '+(sign.disclosures.message?'open':'')+'><summary>Message to recipients</summary><div class="field"><label for="request-message" class="sr-only">Message to recipients</label><textarea id="request-message" rows="3" placeholder="Optional message">'+esc(sign.message)+'</textarea></div></details>'+
 '<details class="disclosure" data-disclosure="destination" '+(sign.disclosures.destination?'open':'')+'><summary>Destination note</summary><div class="field"><label class="sr-only" for="destination-note">Destination note</label><input id="destination-note" value="'+esc(sign.destination)+'" placeholder="Optional preparation note"></div><p class="hint">Preparation note only. No firm repository is connected.</p></details>';
}
function fieldForm(inMain=false){
 const outstanding=unassigned().length;
 return '<h2 class="sr-only" '+(inMain?'id="content-heading" tabindex="-1"':'')+'>Signing fields</h2>'+
 '<p class="field-note">'+(outstanding?outstanding+' field'+(outstanding===1?' needs':'s need')+' a recipient.':'Every field has a recipient.')+'</p>'+
 sign.fields.map(field=>{
  const missing=!sign.recipients.some(person=>person.id===field.recipient);
  return '<section class="sign-field"><div class="row between"><h3>'+esc(field.kind)+'</h3><span class="count">Page '+field.page+'</span></div><div class="assignment"><label for="assign-'+field.id+'">Recipient</label><select class="compact-select '+(missing?'bad-select':'')+'" id="assign-'+field.id+'" data-assign="'+field.id+'" aria-label="Recipient for '+esc(field.kind)+' field '+field.id+'"><option value="" '+(missing?'selected':'')+'>Choose a recipient</option>'+sign.recipients.map(person=>'<option value="'+person.id+'" '+(person.id===field.recipient?'selected':'')+'>'+esc(person.name)+'</option>').join('')+'</select>'+(missing?'<p class="hint needs-assignment">Unassigned</p>':'')+'</div></section>';
 }).join('')+
 '<section class="section"><h3>Add a field</h3><div class="field"><label for="field-kind">Field type</label><select id="field-kind">'+['Signature','Initials','Date'].map(kind=>'<option '+(sign.kind===kind?'selected':'')+'>'+kind+'</option>').join('')+'</select></div>'+textAction('Add field','add-field')+'<p class="hint">Placement cannot be visually verified without PDF rendering.</p></section>';
}
function metadata(){
 return '<section class="metadata-stage"><div class="metadata">'+icon('document','icon file-symbol')+'<h2 id="content-heading" tabindex="-1">Document preview</h2><p class="limit">'+limit+'</p><dl><div class="attribute"><dt>Format</dt><dd>PDF</dd></div><div class="attribute"><dt>Page count</dt><dd>Unavailable</dd></div><div class="attribute"><dt>Source</dt><dd>Synthetic example</dd></div></dl>'+
 (narrow()?'<div class="return">'+textAction('Continue preparation','prepare-recipients')+'</div>':'')+'</div></section>';
}
function review(){
 const data=sign.snapshot || sign;
 const missing=data.fields.filter(field=>!data.recipients.some(person=>person.id===field.recipient));
 return '<article class="review-body"><h1 id="content-heading" tabindex="-1">Review request</h1><p class="review-intro">Check the recipients and assignments for this document.</p><p class="review-state '+(missing.length?'attention':'')+'">'+
 (missing.length?'Assign '+missing.length+' field'+(missing.length===1?'':'s')+' before reviewing.':sign.snapshot?'Review complete in this study. Nothing has been submitted.':'The request is ready for a local review.')+'</p>'+
 '<section class="review-section"><div class="section-heading"><h2>Recipients</h2>'+textAction('Edit recipients','prepare-recipients')+'</div>'+data.recipients.map(person=>'<p class="review-person">'+esc(person.name)+'</p>').join('')+(data.recipients.length?'':'<p class="danger">Add at least one recipient.</p>')+'</section>'+
 '<section class="review-section"><div class="section-heading"><h2>Fields</h2>'+textAction('Edit fields','prepare-fields')+'</div>'+data.fields.map(field=>'<div class="review-field"><div>'+esc(field.kind)+' <span class="muted">· Page '+field.page+'</span></div>'+ (data.recipients.some(person=>person.id===field.recipient)?'<span>'+esc(data.recipients.find(person=>person.id===field.recipient).name)+'</span>':textAction('Assign recipient','assign-focus:'+field.id))+'</div>').join('')+'</section>'+
 (data.message?'<section class="review-section"><h2>Message</h2><p class="section-message">'+esc(data.message)+'</p></section>':'')+
 (data.destination?'<section class="review-section"><h2>Destination note</h2><p>'+esc(data.destination)+'</p></section>':'')+
 '<p class="review-limit">PDF rendering and visual field placement are unavailable in this build. Preparation and local review do not send a request; sending is unavailable.</p></article>';
}
function protectedContent(){
 if(!sign.fileOpen) return '<section class="empty-state"><h1 id="content-heading" tabindex="-1">Choose a PDF to prepare</h1><p>Start with the exact document you want the recipients to review.</p>'+primary('Use example PDF','use-example')+'</section>';
 if(sign.resumeChoice) return '<section class="choice-state"><h1 id="content-heading" tabindex="-1">Resume the local draft?</h1><p>Continue its preparation, or discard the example draft and start again. Editing stays paused until you choose.</p><div class="choices">'+primary('Resume draft','resume','id="resume-draft"')+textAction('Discard draft and start new','discard')+'</div></section>';
 if(sign.confirmClose) return '<section class="choice-state"><h1 id="content-heading" tabindex="-1">Close this local draft?</h1><p>Closing deletes the example draft. The source document is kept.</p><div class="choices">'+primary('Keep working','keep-working','id="keep-working"')+button('Delete draft and close','confirm-close','danger')+'</div></section>';
 return '';
}
function signSide(side){
 if(side==='start'){
  if(!sign.startOpen)return '<aside class="rail" aria-label="Collapsed document context">'+iconButton('end','Expand document context','toggle-start','aria-expanded="false"')+'</aside>';
  const context=sign.surface==='document'?'':'<section class="document-context"><h2>Document</h2><p class="hint">'+limit+'</p><dl class="context-metadata"><div><dt>Format</dt><dd>PDF</dd></div><div><dt>Page count</dt><dd>Unavailable</dd></div></dl></section>';
  return '<aside class="side" aria-label="Document context"><div class="side-top">'+identity('Sign')+iconButton('start','Collapse document context','toggle-start','aria-expanded="true"')+'</div><nav class="review-nav" aria-label="Request views">'+button(icon('prepare')+'Prepare','prepare-recipients','','aria-pressed="'+(sign.surface==='prepare')+'"')+button(icon('document')+'Document','surface:document','','aria-pressed="'+(sign.surface==='document')+'"')+button(icon('review')+'Review','surface:review')+'</nav><div class="side-scroll">'+context+'</div></aside>';
 }
 if(!sign.endOpen)return '<aside class="rail" aria-label="Collapsed fields pane">'+iconButton('start','Expand field tools','toggle-end','aria-expanded="false"')+'</aside>';
 return '<aside class="side" aria-label="Field tools"><div class="side-top"><h2>Fields</h2>'+iconButton('end','Collapse field tools','toggle-end','aria-expanded="true"')+'</div><div class="side-scroll">'+fieldForm()+'</div></aside>';
}
function signView(){
 const protectedState=!sign.fileOpen || sign.resumeChoice || sign.confirmClose;
 const reviewing=sign.surface==='review';
 const simple=protectedState || reviewing;
 let left='',right='',body='';
 if(!narrow()){
  left=simple?'<aside class="side"><div class="side-top">'+identity('Sign')+'</div>'+(protectedState?'':'<nav class="review-nav" aria-label="Request views">'+button(icon('prepare')+'Prepare','prepare-recipients')+button(icon('document')+'Document','surface:document')+'</nav>')+'</aside>':signSide('start');
  if(!simple)right=signSide('end');
 }
 if(protectedState)body=protectedContent();
 else if(reviewing)body=review();
 else if(narrow() && sign.surface==='prepare')body='<div class="body-content">'+workflowTabs()+(sign.step==='recipients'?recipientForm(false):fieldForm(true))+'</div>';
 else if(!narrow() && sign.surface==='prepare')body='<div class="body-content preparation-content">'+recipientForm(true)+'</div>';
 else body=metadata();
 const classes='shell'+(simple?' reviewing':(!sign.startOpen?' start-closed':'')+(!sign.endOpen?' end-closed':''));
 return '<div class="'+classes+'">'+left+'<main class="main">'+signHeader()+recovery()+'<div class="body-scroll">'+body+'</div>'+dock()+footer()+'</main>'+right+'</div>';
}
function taskNav(){
 return '<nav class="task-nav" aria-label="Administration tasks">'+tasks.map((task,index)=>button(icon(taskGlyphs[index])+'<span>'+task+'</span>','task:'+index,'',admin.task===task?'aria-current="page"':'')).join('')+'</nav>';
}
function evidenceBody(inMain=false){
 return '<section><h2 '+(inMain?'id="content-heading" tabindex="-1"':'id="evidence-heading" tabindex="-1"')+'>Backup evidence</h2><p class="hint">No recovery evidence is connected.</p><ul class="evidence-requirements"><li>Backup owner<span>The component responsible for the data and its recovery.</span></li><li>Completed backup<span>Evidence of a completed backup for the intended data.</span></li><li>Successful restore<span>A restoration check with a recorded outcome.</span></li><li>Recovery target<span>The expected recovery point and recovery time.</span></li></ul><p class="evidence-note">A service response establishes availability only. Backup readiness remains unverified until the owning component supplies recovery evidence.</p></section>';
}
function adminTaskBody(){
 if(admin.task!=='System & backups')return '<section class="unavailable"><h2 id="content-heading" tabindex="-1">Unavailable in this build</h2><p>This task requires an authorized firm service. No firm sign-in or connected management operation is available in this study.</p></section>';
 const statuses={'not-checked':'Not checked',failed:'Check failed',responded:'Example services responded',unavailable:'Unavailable'};
 return '<article class="task-summary"><p class="intro">Service availability and backup readiness are separate checks.</p><section class="evidence-section"><div class="evidence-heading"><h2 id="content-heading" tabindex="-1">Service availability</h2><span class="condition" id="availability-state" role="status">'+statuses[admin.check]+'</span></div><p>'+
 (admin.check==='unavailable'?'Firm sign-in and a connected status service are required.':admin.check==='failed'?'The example check could not be completed. Retry to keep the current task and results.':admin.check==='responded'?'The example services responded. This does not establish backup readiness.':'Run the example check to inspect its availability result.')+'</p>'+
 primary(admin.check==='failed'?'Retry':admin.check==='responded'?'Check again':'Check availability','check-service','id="check-service" '+(admin.check==='unavailable'?'disabled':''))+
 '<p class="hint">'+(admin.fixture?'Synthetic fixture. No firm services contacted.':'No authorized service connection is available.')+'</p></section><section class="evidence-section"><div class="evidence-heading"><h2>Backup readiness</h2><span class="condition">Unverified</span></div><p>No backup or restore evidence is connected.</p>'+textAction('View evidence requirements','show-evidence')+'</section></article>';
}
function adminView(){
 const showEvidence=narrow()?admin.surface==='evidence':admin.evidenceOpen;
 const showNav=narrow() && admin.surface==='navigate';
 let body=showNav?'<div class="body-content"><h1 id="content-heading" tabindex="-1">Administration tasks</h1><div class="section">'+taskNav()+'</div></div>':narrow() && showEvidence?'<div class="body-content">'+evidenceBody(true)+'</div>':'<div class="body-content">'+adminTaskBody()+'</div>';
 const left=narrow()?'':'<aside class="side"><div class="side-top">'+identity('Admin')+'</div>'+taskNav()+'</aside>';
 const end=!narrow() && showEvidence?'<aside class="side"><div class="side-top"><span class="caption muted">Evidence requirements</span>'+iconButton('end','Close evidence pane','hide-evidence')+'</div><div class="aside-evidence">'+evidenceBody()+'</div></aside>':'';
 const heading=showNav?'Navigate':narrow() && showEvidence?'System & backups':admin.task;
 const head='<header class="local-header"><div class="grow"><span class="mobile-identity">Linchpin Admin</span><h1 class="file-name">'+esc(heading)+'</h1><p class="status">Firm administration</p></div></header>';
 return '<div class="shell admin'+(!narrow() && showEvidence?' evidence-open':'')+'">'+left+'<main class="main">'+head+'<div class="body-scroll">'+body+'</div>'+dock()+footer()+'</main>'+end+'</div>';
}
function setScenarios(){
 const items=app==='sign'?[['progress','In progress'],['ready','Ready for review'],['failure','Save failure'],['resume','Resume choice'],['empty','No document']]:[['progress','Example checks'],['failure','Failed check'],['unavailable','Service unavailable']];
 document.getElementById('scenario').innerHTML=items.map(([value,label])=>'<option value="'+value+'">'+label+'</option>').join('');
}
function render(options={}){
 const activeId=document.activeElement?.id;
 const selection=document.activeElement && 'selectionStart' in document.activeElement ? [document.activeElement.selectionStart,document.activeElement.selectionEnd]:null;
 const oldScroll=root.querySelector('.body-scroll')?.scrollTop || 0;
 root.innerHTML=app==='sign'?signView():adminView();
 document.body.className=embedded?'embed':'';
 document.getElementById('study-controls').hidden=embedded;
 if(embedded)document.getElementById('study-controls').style.display='none';
 document.querySelectorAll('[data-app]').forEach(control=>control.setAttribute('aria-pressed',String(control.dataset.app===app)));
 document.title='Linchpin — '+(app==='sign'?'Sign':'Admin')+' consolidated workspace';
 if(options.preserve){
  const control=activeId && document.getElementById(activeId);
  if(control){control.focus({preventScroll:true});if(selection && typeof control.setSelectionRange==='function')control.setSelectionRange(...selection);}
  const scroll=root.querySelector('.body-scroll');if(scroll)scroll.scrollTop=oldScroll;
 }
 if(options.focus){const control=document.getElementById(options.focus);control?.focus();control?.scrollIntoView({block:'nearest'});}
 if(options.announce)document.getElementById('announcement').textContent=options.announce;
}
function preparationFocus(){
 if(narrow())return 'prepare-tab-'+sign.step;
 return sign.step==='fields'?(sign.fields.length?'assign-'+sign.fields[0].id:'field-kind'):'recipient-name';
}
function moveSign(surface,step){
 sign.surface=surface;if(step)sign.step=step;
 if(!narrow() && surface==='prepare'){
  if(sign.step==='fields')sign.endOpen=true;
 }
 render({focus:surface==='prepare'?preparationFocus():'content-heading',announce:surface==='prepare'?'Preparation: '+sign.step:surface==='review'?'Review request':'Document preview'});
}
function attemptReview(){
 if(sign.saveFailed){render({focus:'retry-save',announce:'Retry saving before reviewing.'});return;}
 if(sign.recipients.length===0){sign.error='Add a recipient before reviewing.';sign.surface='prepare';sign.step='recipients';render({focus:'recipient-name',announce:sign.error});return;}
 if(unassigned().length){sign.error='Assign every field to a recipient before reviewing.';sign.surface='prepare';if(!narrow())sign.endOpen=true;sign.step='fields';const id=unassigned()[0].id;render({focus:'assign-'+id,announce:sign.error});return;}
 sign.snapshot=JSON.parse(JSON.stringify({recipients:sign.recipients,fields:sign.fields,message:sign.message,destination:sign.destination,version:sign.version}));
 sign.surface='review';sign.error='';render({focus:'content-heading',announce:'Review complete in this study. Nothing submitted.'});
}
function loadScenario(value,options={}){
 if(app==='sign'){
  sign=defaultSign();
  if(value==='ready'){sign.fields[0].recipient=1;sign.surface='review';}
  if(value==='failure')sign.saveFailed=true;
  if(value==='resume')sign.resumeChoice=true;
  if(value==='empty')sign.fileOpen=false;
  render({focus:value==='failure'?'retry-save':value==='resume'?'resume-draft':options.focus===false?undefined:narrow()?'prepare-tab-'+sign.step:'content-heading',announce:'Example state loaded. Only in-memory study data was replaced.'});
 }else{
  admin=defaultAdmin();
  if(value==='failure'){admin.check='failed';admin.attempts=1;}
  if(value==='unavailable'){admin.check='unavailable';admin.fixture=false;}
  render({focus:options.focus===false?undefined:'content-heading',announce:'Example administration state loaded.'});
 }
}
document.addEventListener('click',event=>{
 const appControl=event.target.closest('[data-app]');
 if(appControl){app=appControl.dataset.app;const params=new URLSearchParams(location.search);params.set('app',app);history.replaceState(null,'','?'+params);setScenarios();render({announce:app==='sign'?'Sign study':'Admin study'});return;}
 const control=event.target.closest('[data-action]');if(!control)return;
 const action=control.dataset.action;
 if(action.startsWith('surface:')){
  const surface=action.slice(8);
  if(app==='sign')moveSign(surface);
  else{admin.surface=surface;render({focus:'content-heading',announce:surface==='task'?admin.task:surface==='navigate'?'Administration tasks':'Backup evidence'});}
 }else if(action==='prepare-recipients')moveSign('prepare','recipients');
 else if(action==='prepare-fields')moveSign('prepare','fields');
 else if(action==='review-draft')attemptReview();
 else if(action==='add-field'){
  sign.fields.push({id:Math.max(0,...sign.fields.map(field=>field.id))+1,kind:sign.kind,recipient:null,page:1});changed();render({announce:'Field added. Choose its recipient.'});
 }else if(action.startsWith('assign-focus:')){sign.surface='prepare';sign.step='fields';render({focus:'assign-'+action.slice(13),announce:'Choose the field recipient.'});}
 else if(action==='toggle-start'){sign.startOpen=!sign.startOpen;render({announce:sign.startOpen?'Request details expanded':'Request details collapsed'});}
 else if(action==='toggle-end'){sign.endOpen=!sign.endOpen;render({announce:sign.endOpen?'Field tools expanded':'Field tools collapsed'});}
 else if(action==='close-document'){
  if(sign.saveFailed){sign.error='Recover the unsaved changes before closing.';render({focus:'retry-save',announce:sign.error});}
  else{sign.confirmClose=true;render({focus:'keep-working',announce:'Closing deletes the example draft; choose how to continue.'});}
 }else if(action==='keep-working'){sign.confirmClose=false;render({focus:sign.surface==='prepare'?preparationFocus():'content-heading',announce:'Draft kept.'});}
 else if(action==='confirm-close'){sign=defaultSign();sign.fileOpen=false;render({focus:'content-heading',announce:'Example draft closed. No file was deleted.'});}
 else if(action==='retry-save'){sign.saveFailed=false;sign.error='';render({focus:sign.surface==='prepare'?preparationFocus():'content-heading',announce:'Recovery simulated successfully. Edits retained; no file was saved.'});}
 else if(action==='resume'){sign.resumeChoice=false;render({focus:preparationFocus(),announce:'Example draft resumed.'});}
 else if(action==='discard'){sign.resumeChoice=false;sign.recipients=[];sign.fields=[];sign.message='';sign.destination='';sign.snapshot=null;render({focus:'recipient-name',announce:'Example draft discarded. Source document retained.'});}
 else if(action==='use-example'){sign=defaultSign();render({focus:preparationFocus(),announce:'Example PDF selected. Nothing uploaded.'});}
 else if(action.startsWith('task:')){admin.task=tasks[Number(action.slice(5))]||tasks[0];admin.surface='task';admin.evidenceOpen=false;render({focus:'content-heading',announce:admin.task});}
 else if(action==='show-evidence'){admin.evidenceOpen=true;admin.surface=narrow()?'evidence':'task';render({focus:narrow()?'content-heading':'evidence-heading',announce:'Backup evidence requirements'});}
 else if(action==='hide-evidence'){admin.evidenceOpen=false;render({focus:'content-heading',announce:'Evidence pane closed'});}
 else if(action==='check-service' && admin.fixture){admin.attempts++;admin.check=admin.attempts===1?'failed':'responded';render({focus:'check-service',announce:admin.check==='failed'?'Example availability check failed. Retry is available.':'Example services responded. Backup readiness remains unverified.'});}
});
document.addEventListener('submit',event=>{
 if(event.target.id!=='recipient-form')return;
 event.preventDefault();const name=sign.nameBuffer.trim();
 if(!name){document.getElementById('recipient-name').focus();return;}
 sign.recipients.push({id:Math.max(0,...sign.recipients.map(person=>person.id))+1,name});sign.nameBuffer='';changed();render({focus:'recipient-name',announce:'Recipient added to this study.'});
});
document.addEventListener('input',event=>{
 if(event.target.id==='recipient-name')sign.nameBuffer=event.target.value;
 if(event.target.id==='request-message'){sign.message=event.target.value;changed();}
 if(event.target.id==='destination-note'){sign.destination=event.target.value;changed();}
});
document.addEventListener('change',event=>{
 if(event.target.id==='field-kind')sign.kind=event.target.value;
 if(event.target.dataset.assign){const field=sign.fields.find(item=>item.id===Number(event.target.dataset.assign));if(field){field.recipient=event.target.value?Number(event.target.value):null;changed();render({focus:'assign-'+field.id,announce:field.recipient?'Field recipient assigned.':'Field is unassigned.'});}}
});
document.addEventListener('toggle',event=>{
 if(event.target.matches?.('details[data-disclosure]'))sign.disclosures[event.target.dataset.disclosure]=event.target.open;
},true);
document.addEventListener('keydown',event=>{
 if(event.key!=='Escape')return;
 const menu=root.querySelector('.menu[open]');if(menu){menu.open=false;menu.querySelector('summary').focus();event.preventDefault();}
});
document.getElementById('load-example').addEventListener('click',()=>loadScenario(document.getElementById('scenario').value));
document.getElementById('appearance').addEventListener('click',event=>{const dark=document.documentElement.dataset.theme!=='dark';document.documentElement.dataset.theme=dark?'dark':'light';event.target.setAttribute('aria-pressed',String(dark));});
matchMedia('(max-width:720px)').addEventListener('change',()=>render({preserve:true}));
setScenarios();render();
const initialState=query.get('state');
if(initialState && [...document.getElementById('scenario').options].some(option=>option.value===initialState)){document.getElementById('scenario').value=initialState;loadScenario(initialState,{focus:false});}
