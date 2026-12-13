// Settings content is local. Provider credentials are never part of S.config.
const action = (label, onclick, strong=false) => h('button',{type:'button',class:'btn'+(strong?'':' ghost'),onclick},label);
const choices = () => S.meta.clis.map(c=>[c.id,c.name]);
let editing = null, providerScope = 'global';
function routing(){
  const local = providerScope==='workspace', routes=S.config.ai.routes;
  const prefix=local?S.config.current_space+':':'';
  const scope=key=>action(key==='workspace'?'This workspace':'All workspaces',()=>{providerScope=key;render()},providerScope===key);
  const items=[['summary','Summaries · /summarize'],['coding','Coding and site styles · /code'],['debug','Debugging · /debug'],['research','Research · /research'],['search','Search browsing history'],['organize','Organize tabs']];
  if(local)items.unshift(['default','Workspace assistant']);
  return h('div',{},h('div',{class:'provider-actions'},scope('global'),scope('workspace')),
    items.map(([id,label])=>{
      const key=prefix+id;
      const update=value=>{const next={...routes}; if(value)next[key]=value;else delete next[key];set('/ai/routes',next)};
      return row({label,ctl:()=>select('',[['',local?'Inherit':'Current assistant'],...choices()],update,routes[key]||'')});
    }));
}
function providerList(){
  const providers=S.config.ai.providers;
  const list=h('div',{class:'provider-list'});
  for(const p of S.meta.providers){
    const old=providers.find(c=>c.id===p.id);
    const open=editing===p.id;
    const mark=h('span',{class:'provider-icon','aria-hidden':'true'});
    if(S.meta.brands[p.id])mark.innerHTML=S.meta.brands[p.id];else mark.textContent='</>';
    const toggle=action(open?'Close':old?'Manage':'Connect',()=>{editing=open?null:p.id;render(); document.getElementById('connect-'+p.id)?.focus({preventScroll:true}); if(editing)document.querySelector('.provider-form')?.scrollIntoView({block:'center'})});
    toggle.id='connect-'+p.id;toggle.setAttribute('aria-expanded',String(open));
    const details=h('div',{class:'txt'},h('div',{class:'lbl'},p.name),h('div',{class:'desc'},old?'Saved · '+old.model:p.endpoint?new URL(p.endpoint).host:'Your own API endpoint'));
    list.append(h('div',{class:'row'},mark,details,toggle));
    if(open) list.append(providerForm(p,old));
  }
  return list;
}
function providerForm(p,old){
  const field=(id,placeholder,value='')=>h('input',{id:'provider-'+id,class:'inp wide',type:id==='key'?'password':'text',autocomplete:id==='key'?'new-password':'off',autocapitalize:'off',spellcheck:'false',value,placeholder});
  const endpoint=field('endpoint',p.id==='azure'?'https://resource.openai.azure.com/openai/v1':'https://example.com/v1',p.endpoint||old?.endpoint||'');
  endpoint.readOnly=!!p.endpoint;
  const key=field('key',old?.keyed?'Saved in Keychain · leave blank to keep':p.endpoint.startsWith('http:')?'Optional on this Mac':'Stored in macOS Keychain');
  const model=field('model',p.id==='azure'?'Deployment name':'Enter a model ID',old?.model);
  const additional=field('additional','Optional · comma-separated IDs',(old?.additional||[]).join(', '));
  const models=h('datalist',{id:'provider-models'});model.setAttribute('list',models.id);
  const status=h('div',{class:'desc',role:'status',id:'provider-status'},'Testing sends a short sample prompt and may incur a charge. Saving makes no request.');
  const send=op=>{
    if(op==='remove' && !confirmRemove){confirmRemove=true;remove.textContent='Confirm disconnect';return}
    const request={kind:'provider',op,id:p.id,model:model.value,additional:additional.value,endpoint:endpoint.value,key:key.value};
    if(op==='save'||op==='remove')key.value='';
    status.textContent='Working…';
    post(request);
  };
  let confirmRemove=false;
  const remove=action('Disconnect',()=>send('remove'));
  const label=(title,input)=>h('label',{},title,input);
  const pinned=S.config.dock_apps.some(a=>a.url.replace(/\/$/,'')===p.site);
  return h('div',{class:'provider-form','data-provider':p.id},
    label('API base URL',endpoint),label('API key',key),label('Primary model',model),models,label('Other models for task defaults',additional),
    h('div',{class:'provider-actions'},action('Load models',()=>send('models')),action('Test',()=>send('test')),action('Save',()=>send('save'),true),old?remove:null,
    p.site&&!pinned?action('Pin web app',()=>post({kind:'provider-dock',id:p.id})):null),status);
}
function providerResult(data){
  toast(data.message);
  const form=document.querySelector('.provider-form');
  if(form?.dataset.provider!==data.id)return;
  form.querySelector('#provider-status').textContent=data.message;
  if(data.models.length){
    const model=form.querySelector('#provider-model');
    form.querySelector('datalist').replaceChildren(...data.models.map(value=>h('option',{value})));
    if(!model.value)model.value=data.models[0];
    if(data.models.length>1){model.focus();model.select();}
  }
}
function welcome(page){
  const mark=h('div',{class:'appicon'}); mark.innerHTML=APP_ICON;
  page.append(h('div',{class:'about'},mark,h('div',{},h('h1',{},'Welcome to Velox'),h('p',{class:'lead'},'Browse immediately, or set up your workspace first.'))),
    renderGroup({id:'welcome'},{title:'Make it yours',rows:[
      {label:'Appearance',ctl:()=>seg('/appearance/theme',[['light','Light'],['dark','Dark'],['system','Auto']])},
      {label:'Bring your bookmarks',desc:'Choose Favorites in Library to import an HTML file.',ctl:()=>action('Open Library',()=>post({kind:'setup-library'}))},
      {label:'AI providers',desc:'Use a local model, an installed assistant or your own API key.',ctl:()=>action('Choose providers',()=>go('ai'))},
      {label:'T3 Code',desc:S.meta.connections.t3,ctl:()=>action('Set up T3',()=>post({kind:'setup-t3'}))}
    ]}),h('p',{class:'lead'},'No Velox account required. AI features are optional. Settings and saved pages stay on this Mac.'),
    h('div',{class:'provider-actions'},action('Start browsing',()=>post({kind:'setup-finish'}),true)));
}
