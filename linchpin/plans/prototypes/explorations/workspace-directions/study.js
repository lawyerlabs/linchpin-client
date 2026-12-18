'use strict';
const params=new URLSearchParams(location.search);
let direction=['document','guided','review'].includes(params.get('direction'))?params.get('direction'):'document';
let app=params.get('app')==='admin'?'admin':'sign';
const embedded=params.get('embed')==='1';
let navigationStyle=['labels','icons-labels','icons'].includes(params.get('nav'))?params.get('nav'):'icons-labels';
const names={document:'Document first',guided:'Guided preparation',review:'Review first'};
let surface=direction==='review'?'review':'workspace';
let step=1,adminStep=0,adminTask='System & backups',requestTab=0,toolsTab=0;
let recipients=['Example signer','Example reviewer'],newName='',message='Please review this synthetic service agreement before signing.';
let fields=[{kind:'Signature',recipient:0},{kind:'Initials',recipient:1}];
let failure=false,reviewed=false,adminStatus='Unverified';
const root=document.getElementById('app');
// Original geometric line icons for this study; not copied from a vendor icon set.
const iconPaths={
 back:'<path d="m14 5-7 7 7 7M7 12h14"/>',
 next:'<path d="m10 5 7 7-7 7M3 12h14"/>',
 document:'<path d="M6 3h8l4 4v14H6zM14 3v5h4M9 12h6M9 16h6"/>',
 request:'<circle cx="9" cy="8" r="3"/><path d="M3 20v-2a6 6 0 0 1 12 0v2M16 5a3 3 0 0 1 0 6M18 14a5 5 0 0 1 3 4v2"/>',
 tools:'<path d="M3 7h18M7 3v8M3 17h18M16 13v8"/>',
 review:'<path d="M7 3h10v3h3v15H4V6h3zM8 13l3 3 5-6"/>',
 task:'<rect x="5" y="3" width="14" height="18" rx="1"/><path d="M8 8h8M8 12h8M8 16h5"/>',
 navigate:'<path d="M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01"/>',
 details:'<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7h.01"/>',
 fields:'<path d="M4 4h7v7H4zM14 4h6v7h-6zM4 14h7v6H4zM14 14h6v6h-6z"/>',
 people:'<circle cx="9" cy="8" r="3"/><path d="M3 20v-2a6 6 0 0 1 12 0v2M16 5a3 3 0 0 1 0 6M18 14a5 5 0 0 1 3 4v2"/>',
 signing:'<path d="m4 20 4-1L20 7l-4-4L4 15zM13 6l4 4M3 21h18"/>',
 sharing:'<rect x="4" y="10" width="16" height="11" rx="1"/><path d="M8 10V7a4 4 0 0 1 8 0v3M12 14v3"/>',
 mail:'<rect x="3" y="5" width="18" height="14" rx="1"/><path d="m3 6 9 7 9-7"/>',
 more:'<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>'
};
const icon=name=>'<svg class="nav-icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false">'+(iconPaths[name]||iconPaths.details)+'</svg>';
const navFace=(label,name)=>icon(name)+'<span class="nav-label">'+esc(label)+'</span>';
function setNavigationStyle(style,announce=false){
 if(!['labels','icons-labels','icons'].includes(style))return;
 navigationStyle=style;root.dataset.navigation=style;
 document.getElementById('navigation-style').value=style;
 const query=new URLSearchParams(location.search);query.set('nav',style);history.replaceState(null,'','?'+query);
 if(announce)document.getElementById('announcement').textContent='Navigation style: '+({labels:'labels only','icons-labels':'icons and labels',icons:'icons only'})[style];
}

const esc=s=>String(s).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const button=(label,action,cls='',attrs='')=>'<button class="'+cls+'" data-action="'+action+'" '+attrs+'>'+label+'</button>';
const primary=(label,action)=>button(label,action,'primary');
const textButton=(label,action)=>button(label,action,'text-action');
const status=()=>failure?'Simulation: changes not saved':reviewed?'Simulation: review ready':'Synthetic request · not sent';
const footer=()=>'<footer class="study-foot">Interactive design study · synthetic data · no saving, uploading or sending.</footer>';
const brand=()=>'<div class="brand-row"><div class="brand">Linchpin<small>'+ (app==='sign'?'Sign':'Admin')+'</small></div></div>';
const menu=()=>'<details class="menu-wrap"><summary aria-label="More study actions" title="More study actions">'+icon('more')+'<span class="sr-only">More</span></summary><div class="menu-content">'+button('Simulate save failure','fail')+button('Reset study','reset')+'</div></details>';
const docHeader=()=>'<header class="content-header"><div class="grow"><span class="mobile-brand">Linchpin Sign</span><div class="document-name">Service agreement.pdf</div><p class="status">'+status()+'</p></div>'+(direction==='guided'?'':primary('Review draft','review'))+menu()+'</header>';
const notice=()=>failure?'<div class="notice" role="alert"><p>Simulated save failure. Your study edits are retained.</p>'+textButton('Retry simulation','retry')+'</div>':reviewed?'<div class="notice good" role="status">Review state simulated. Nothing has been submitted.</div>':'';
const paper=()=>'<div class="document-stage"><div class="preview-label"><span>Illustrative page · renderer study</span><span>1 / 1</span></div><article class="paper" aria-label="Illustrative synthetic document"><p class="paper-note">SYNTHETIC DOCUMENT</p><h2>Service agreement</h2><p>This example document gives each design direction the same content to work with. It has no legal effect.</p><h3>1. Scope of work</h3><p>The example company and its service provider agree to the work described in this demonstration.</p><h3>2. Timing and review</h3><p>The participants review the same document and confirm the details before the next step.</p><h3>3. Confirmation</h3><p>Names and signing fields shown in this study are fictional.</p><div class="signature">Signature · '+esc(recipients[0]||'Unassigned')+'</div></article></div>';
const tabs=(items,selected,action)=>'<div class="pane-tabs">'+items.map((label,i)=>button(navFace(label,action==='request-tab'?(i?'document':'request'):(i?'details':'fields')),action+':'+i,'','aria-label="'+esc(label)+'" title="'+esc(label)+'" aria-pressed="'+(i===selected)+'"')).join('')+'</div>';
function request(){
 if(requestTab===1)return tabs(['Request','Document'],requestTab,'request-tab')+'<h2>Document information</h2><dl class="summary-list"><div class="property"><dt>File</dt><dd>Service agreement.pdf</dd></div><div class="property"><dt>Source</dt><dd>Synthetic study</dd></div><div class="property"><dt>Preview</dt><dd>Illustrative only</dd></div></dl><p class="hint">The native app currently supports metadata-only preview. This HTML is a visual proposal.</p>';
 return tabs(['Request','Document'],requestTab,'request-tab')+'<section><h2>Recipients</h2>'+recipients.map((name,i)=>'<div class="name-row"><span class="initial">'+String(i+1).padStart(2,'0')+'</span><div><p>'+esc(name)+'</p><p class="meta">Recipient '+(i+1)+'</p></div></div>').join('')+'<form id="recipient-form"><div class="field"><label for="new-recipient">Recipient name</label><input id="new-recipient" name="recipient" autocomplete="off" value="'+esc(newName)+'" placeholder="Add a recipient"></div><button type="submit" class="text-action">Add recipient</button></form></section><section class="section"><h3>Message to recipients</h3><div class="field"><label for="message" class="sr-only">Message to recipients</label><textarea id="message" rows="3">'+esc(message)+'</textarea></div></section><details class="section"><summary>Destination note</summary><p class="hint">Preparation note only. No firm repository is connected.</p><label for="destination">Study note</label><input id="destination" placeholder="Optional note"></details>';
}
function fieldTools(){
 const fieldsHtml=fields.map((f,i)=>'<div class="field-row"><div class="row between"><h3>'+esc(f.kind)+'</h3><span class="caption muted">Page 1</span></div><label class="sr-only" for="assign-'+i+'">Assign field '+(i+1)+' to</label><select id="assign-'+i+'" data-field="'+i+'"><option value="-1" '+(f.recipient<0?'selected':'')+'>Unassigned</option>'+recipients.map((r,n)=>'<option value="'+n+'" '+(f.recipient===n?'selected':'')+'>'+esc(r)+'</option>').join('')+'</select></div>').join('');
 return tabs(['Fields','Request status'],toolsTab,'tools-tab')+(toolsTab===1?'<h2>Request status</h2><dl class="summary-list"><div class="property"><dt>Recipients</dt><dd>'+recipients.length+'</dd></div><div class="property"><dt>Fields</dt><dd>'+fields.length+'</dd></div><div class="property"><dt>Unassigned</dt><dd>'+fields.filter(f=>f.recipient<0).length+'</dd></div></dl><p class="hint">Local preparation study. Sending is not available.</p>':'<h2>Signing fields</h2>'+fieldsHtml+'<div class="field"><label for="kind">Field type</label><select id="kind"><option>Signature</option><option>Initials</option><option>Date</option></select></div>'+textButton('Add field','add-field')+'<p class="hint">Placement is illustrative and cannot be verified against a rendered PDF in the native build.</p>');
}
function summary(full=false){return '<div class="review-heading"><h2>Review request</h2>'+textButton('Edit request','edit-request')+'</div><p class="review-state">'+recipients.length+' recipients · '+fields.length+' fields · '+fields.filter(f=>f.recipient<0).length+' unassigned</p>'+(full?'<div class="compact-doc"><span class="doc-mark">PDF</span><div><h3>Service agreement.pdf</h3><p class="caption muted">Synthetic document · illustrative preview</p></div></div>':'')+'<section class="review-section"><div class="review-heading"><h3>Recipients</h3>'+textButton('Edit','edit-request')+'</div>'+recipients.map((r,i)=>'<div class="list-line">'+esc(r)+'<small>Recipient '+(i+1)+'</small></div>').join('')+'</section><section class="review-section"><div class="review-heading"><h3>Fields</h3>'+textButton('Edit','edit-fields')+'</div>'+fields.map(f=>'<div class="list-line">'+esc(f.kind)+'<small>Page 1 · '+esc(recipients[f.recipient]||'Unassigned')+'</small></div>').join('')+'</section><section class="review-section"><h3>Message</h3><p>'+esc(message)+'</p></section><section class="review-section"><h3>Delivery</h3><p>Not sent. Provider sending is unavailable in this study.</p></section>'+(full&&direction==='guided'?'<div class="stage-action">'+primary('Review draft','review')+'</div>':'');}
const signSteps=['Document','Recipients','Fields','Review'];
const stepsNav=(mobile=false)=>'<nav class="'+(mobile?'mobile-stages':'nav-list')+'" aria-label="Preparation stages">'+signSteps.map((s,i)=>button((mobile?'':'<span class="step-number">'+(i+1)+'</span>')+s,'step:'+i,'',i===step?'aria-current="step"':'')).join('')+'</nav>';
function guidedBody(){
 let body=step===0?'<h1>Choose the document</h1><p class="intro">Start with the exact PDF that the participants will review.</p><div class="compact-doc section"><span class="doc-mark">PDF</span><div><h3>Service agreement.pdf</h3><p class="caption muted">Synthetic example document</p></div></div><p class="hint">This study uses an illustrative page. No file is opened or uploaded.</p>':step===1?'<h1>Who needs to sign?</h1><p class="intro">Keep the request details together before adding fields.</p><div class="section">'+request()+'</div>':step===2?'<h1>Add the signing fields</h1><p class="intro">Assign each field to the intended recipient.</p><div class="section">'+fieldTools()+'</div>':summary(true);
 return '<div class="reading"><p class="step-caption">Step '+(step+1)+' of 4</p>'+body+(step<3?'<div class="stage-action">'+(step>0?textButton('Back','step:'+(step-1)):'')+primary('Continue to '+signSteps[step+1].toLowerCase(),'step:'+(step+1))+'</div>':'')+'</div>';
}
function mobileNav(){
 if(direction==='guided'){
  const stage=app==='sign'?step:adminStep;
  const last=app==='sign'?3:2;
  const prefix=app==='sign'?'step:':'admin-step:';
  const back=button(icon('back')+'<span>Back</span>',prefix+Math.max(0,stage-1),'',stage===0?'disabled':'');
  const next=stage<last?button('<span>Continue</span>'+icon('next'),prefix+(stage+1),'primary'):
   app==='sign'?primary('Review draft','review'):textButton('Service checks','admin-step:0');
  return '<nav class="mobile-destinations guided-actions" aria-label="Preparation actions">'+back+next+'</nav>';
 }
 const destinations=[['workspace',app==='admin'?'Task':'Document',app==='admin'?'task':'document'],['request',app==='admin'?'Navigate':'Request',app==='admin'?'navigate':'request'],['tools',app==='admin'?'Details':'Tools',app==='admin'?'details':'tools']];
 if(direction==='review')destinations.push(['review','Review','review']);
 return '<nav class="mobile-destinations" aria-label="Workspace destinations">'+destinations.map(([key,label,glyph])=>button(navFace(label,glyph),'surface:'+key,'','aria-label="'+label+'" title="'+label+'" aria-pressed="'+(surface===key)+'"')).join('')+'</nav>';
}

function sign(){
 const narrow=matchMedia('(max-width:720px)').matches;
 let start=brand()+(direction==='guided'?stepsNav()+'<p class="step-note">One document, one request.<br>Each step keeps the same document identity.</p>':direction==='review'?'<nav class="nav-list" aria-label="Request sections">'+button(navFace('Document','document'),'surface:workspace','','aria-label="Document" title="Document" aria-current="page"')+button(navFace('Request details','request'),'edit-request','','aria-label="Request details" title="Request details"')+button(navFace('Signing fields','fields'),'edit-fields','','aria-label="Signing fields" title="Signing fields"')+'</nav>':'<div class="pane-body">'+request()+'</div>');
 let end=direction==='guided'?'<div class="pane-body"><h3>Before review</h3><ul class="checklist"><li><span class="check">'+(recipients.length?'Ready':'Check')+'</span>Recipients named</li><li><span class="check">'+(fields.every(f=>f.recipient>=0)?'Ready':'Check')+'</span>Fields assigned</li><li><span class="check">Local</span>Nothing submitted</li></ul><p class="hint">Stages guide preparation. They do not authorize sending.</p></div>':direction==='review'?'<div class="pane-body section">'+summary()+'</div>':'<div class="pane-title"><h3>Document tools</h3></div><div class="pane-body">'+fieldTools()+'</div>';
 let body;
 if(direction==='guided')body=guidedBody();
 else if(narrow)body=surface==='request'?'<div class="reading">'+request()+'</div>':surface==='tools'?'<div class="reading">'+fieldTools()+'</div>':surface==='review'?'<div class="reading">'+summary(true)+'</div>':paper();
 else if(direction==='review'&&surface==='request')body='<div class="reading">'+request()+'</div>';
 else if(direction==='review'&&surface==='tools')body='<div class="reading">'+fieldTools()+'</div>';
 else if(surface==='review'&&direction==='document')body='<div class="reading">'+summary(true)+'</div>';
 else body=paper();
 return '<div class="shell '+(embedded?'embed':'')+'"><aside class="start" aria-label="Request navigation">'+(narrow?'':start)+'</aside><main class="content" id="main"><div>'+docHeader()+notice()+'</div>'+(direction==='guided'?stepsNav(true):'')+'<div class="body-scroll">'+body+'</div>'+mobileNav()+footer()+'</main><aside class="end" aria-label="Contextual tools">'+(narrow?'':end)+'</aside></div>';
}
const adminTasks=['Set up your firm','People & access','Signing setup','Secure sharing','Email delivery','Activity & audit','System & backups'];
const adminStages=['Service checks','Backup evidence','Review'];
const adminSteps=(mobile=false)=>'<nav class="'+(mobile?'mobile-stages':'nav-list')+'" aria-label="Verification stages">'+adminStages.map((s,i)=>button((mobile?'':'<span class="step-number">'+(i+1)+'</span>')+s,'admin-step:'+i,'',i===adminStep?'aria-current="step"':'')).join('')+'</nav>';
function adminChecks(){return '<section class="task-group"><h2>Service availability</h2><p class="muted">'+(adminStatus==='Unverified'?'An availability response has not been verified.':esc(adminStatus))+'</p><div class="section">'+(direction==='guided'?textButton:primary)(adminStatus==='Simulated check failed'?'Retry simulation':'Simulate availability check','check')+'</div><p class="hint">Synthetic fixture only. No firm service is contacted.</p></section>';}
function backup(){return '<section class="task-group"><h2>Backup readiness</h2><p>Unverified</p><p class="hint">A service response cannot verify backups. Recovery evidence must come from the component that owns the data.</p></section>';}
function adminSummary(){return '<h1>Review verification</h1><p class="intro">Keep evidence and unknowns separate.</p><dl class="summary-list section"><div class="property"><dt>Service availability</dt><dd>'+esc(adminStatus)+'</dd></div><div class="property"><dt>Backup readiness</dt><dd>Unverified</dd></div><div class="property"><dt>Source</dt><dd>Synthetic fixture</dd></div></dl><div class="section">'+textButton('Return to service checks','admin-step:0')+'</div>';}
function admin(){
 const narrow=matchMedia('(max-width:720px)').matches;
 let nav=direction==='guided'?adminSteps():('<nav class="nav-list" aria-label="Administration tasks">'+adminTasks.map((t,i)=>button(navFace(t,['task','people','signing','sharing','mail','review','tools'][i]),'task:'+t,'','aria-label="'+esc(t)+'" title="'+esc(t)+'" '+(t===adminTask?'aria-current="page"':''))).join('')+'</nav>');
 let body;
 if(direction==='guided')body='<p class="step-caption">Step '+(adminStep+1)+' of 3</p>'+(adminStep===0?'<h1>Check service availability</h1><p class="intro">Establish what can be verified before reviewing setup.</p>'+adminChecks():adminStep===1?'<h1>Check the backup evidence</h1>'+backup():adminSummary())+(adminStep<2?'<div class="stage-action">'+primary('Continue to '+adminStages[adminStep+1].toLowerCase(),'admin-step:'+(adminStep+1))+'</div>':'');
 else if(narrow&&surface==='request')body='<h1>Administration tasks</h1><div class="section">'+nav+'</div>';
 else if(narrow&&surface==='tools')body='<h1>What can be verified</h1><p class="intro">Availability and backup readiness are separate checks.</p>'+backup()+'<section class="section"><h3>About the fixture</h3><p class="hint">The simulation exercises a failed check and a retry. It cannot verify a real firm service.</p></section>';
 else if(direction==='review')body=adminSummary()+'<div class="section">'+textButton('Open service checks','admin-edit')+'</div>'+(surface==='admin-edit'?adminChecks()+backup():'');
 else body='<h1>'+esc(adminTask)+'</h1><p class="intro">'+(adminTask==='System & backups'?'Understand what is verified, what needs attention, and what remains unknown.':'This task requires a connected, authorized firm service.')+'</p>'+(adminTask==='System & backups'?adminChecks()+backup():'<p class="empty">Unavailable in this build.</p>');
 const head='<header class="content-header"><div class="grow"><span class="mobile-brand">Linchpin Admin</span><div class="document-name">'+(direction==='guided'?'Firm setup':esc(adminTask))+'</div><p class="status">Synthetic fixture · no firm services contacted</p></div></header>';
 let support=direction==='review'?'<h3>Evidence before confidence</h3><p class="hint section">A successful service response establishes availability in the simulation. It does not establish authorization, backup readiness or recoverability.</p>':'<h3>What the check verifies</h3><p class="hint section">The fixture exercises availability and retry. Backup evidence stays explicitly unverified.</p>';
 return '<div class="admin"><div class="shell '+(embedded?'embed':'')+'"><aside class="start" aria-label="Administration navigation">'+brand()+nav+'</aside><main class="content" id="main">'+head+(direction==='guided'?adminSteps(true):'')+'<div class="body-scroll"><div class="reading">'+body+'</div></div>'+mobileNav()+footer()+'</main><aside class="end" aria-label="Verification context"><div class="pane-body section">'+support+'</div></aside></div></div>';
}
function render(announce=''){
 document.title='Linchpin — '+names[direction]+' ('+(app==='sign'?'Sign':'Admin')+')';
 document.body.className='study-page '+direction+(embedded?' embed':'');
 root.dataset.navigation=navigationStyle;
 document.getElementById('study-controls').hidden=embedded;
 if(embedded)document.getElementById('study-controls').style.display='none';
 root.innerHTML=app==='sign'?sign():admin();
 document.querySelectorAll('[data-app]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.app===app)));
 document.getElementById('direction').value=direction;
 if(announce)document.getElementById('announcement').textContent=announce;
}
function focusContent(){const heading=root.querySelector('.body-scroll h1,.body-scroll h2');if(heading){heading.tabIndex=-1;heading.focus({preventScroll:true});}}
document.addEventListener('click',event=>{
 const appButton=event.target.closest('[data-app]');if(appButton){app=appButton.dataset.app;surface=direction==='review'?'review':'workspace';render(app==='sign'?'Sign study':'Admin study');return;}
 const target=event.target.closest('[data-action]');if(!target)return;
 const action=target.dataset.action;
 if(action.startsWith('surface:')){surface=action.slice(8);render();focusContent();}
 else if(action.startsWith('step:')){step=Number(action.slice(5));render('Preparation stage: '+signSteps[step]);focusContent();}
 else if(action.startsWith('admin-step:')){adminStep=Number(action.slice(11));render('Verification stage: '+adminStages[adminStep]);focusContent();}
 else if(action.startsWith('task:')){adminTask=action.slice(5);surface='workspace';render(adminTask);focusContent();}
 else if(action.startsWith('request-tab:')){requestTab=Number(action.slice(12));render();}
 else if(action.startsWith('tools-tab:')){toolsTab=Number(action.slice(10));render();}
 else if(action==='edit-request'){surface='request';step=1;requestTab=0;render('Request details');focusContent();}
 else if(action==='edit-fields'){surface='tools';step=2;toolsTab=0;render('Signing fields');focusContent();}
 else if(action==='review'){reviewed=true;surface='review';if(direction==='guided')step=3;render('Simulated review ready. Nothing submitted.');focusContent();}
 else if(action==='add-field'){fields.push({kind:document.getElementById('kind').value,recipient:0});reviewed=false;render('Field added to study');}
 else if(action==='fail'){failure=true;render('Simulated save failure. Your study edits are retained.');root.querySelector('[data-action="retry"]').focus();}
 else if(action==='retry'){failure=false;render('Simulation recovered. No file was saved.');}
 else if(action==='check'){adminStatus=adminStatus==='Simulated check failed'?'Simulated response received':'Simulated check failed';render(adminStatus);root.querySelector('[data-action="check"]')?.focus();}
 else if(action==='admin-edit'){surface='admin-edit';render();focusContent();}
 else if(action==='reset')location.reload();
});
document.addEventListener('submit',event=>{if(event.target.id!=='recipient-form')return;event.preventDefault();if(!newName.trim()){document.getElementById('new-recipient').focus();return;}recipients.push(newName.trim());newName='';reviewed=false;render('Recipient added to study');document.getElementById('new-recipient').focus();});
document.addEventListener('input',event=>{if(event.target.id==='new-recipient')newName=event.target.value;if(event.target.id==='message'){message=event.target.value;reviewed=false;}});
document.addEventListener('change',event=>{if(event.target.dataset.field!==undefined){fields[Number(event.target.dataset.field)].recipient=Number(event.target.value);reviewed=false;}if(event.target.id==='direction'){direction=event.target.value;step=1;adminStep=0;surface=direction==='review'?'review':'workspace';const q=new URLSearchParams(location.search);q.set('direction',direction);history.replaceState(null,'','?'+q);render();}});
document.getElementById('appearance').addEventListener('click',event=>{const dark=document.documentElement.dataset.theme!=='dark';document.documentElement.dataset.theme=dark?'dark':'light';event.target.setAttribute('aria-pressed',String(dark));});
matchMedia('(max-width:720px)').addEventListener('change',()=>render());
setNavigationStyle(navigationStyle);
render();

document.addEventListener('keydown',event=>{if(event.key==='Escape'){const open=document.querySelector('details.menu-wrap[open]');if(open){open.open=false;open.querySelector('summary').focus();event.preventDefault();}}});

document.getElementById('navigation-style').addEventListener('change',event=>setNavigationStyle(event.target.value,true));
window.addEventListener('message',event=>{if(event.origin===location.origin&&event.source===parent&&event.data?.type==='linchpin-study-navigation')setNavigationStyle(event.data.mode,true);});
