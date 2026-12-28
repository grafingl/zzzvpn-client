// Run with Node. The page sees only fake browser objects, no browser/permissions.
import assert from 'node:assert/strict'
import vm from 'node:vm'
import fs from 'node:fs'
const standalone=new URL('./BrowserCheck.html',import.meta.url)
const html=fs.readFileSync(fs.existsSync(standalone)?standalone:new URL('../../crates/app/assets/BrowserCheck.html',import.meta.url),'utf8')
const script=html.split('<script>')[1].split('</script>')[0]
assert.match(html,/connect-src 'none'/)
assert.doesNotMatch(script,/\b(fetch|sendBeacon|XMLHttpRequest|WebSocket|localStorage|indexedDB|getUserMedia|getCurrentPosition|writeText)\b/)
const nodes=new Map()
function element(){
  return {textContent:'',width:320,height:180,listeners:{},checked:false,
    addEventListener(name,fn){this.listeners[name]=fn},
    appendChild(){},replaceChildren(){},selectedIndex:0,getContext(){return null}}
}
for(const [,id] of html.matchAll(/ id="([a-z0-9]+)"/gi)){
  assert(!nodes.has(id));nodes.set(id,element())
}
const el=id=>{assert(nodes.has(id),id);return nodes.get(id)}
const navigator={languages:['fr-CA','en-US'],userAgent:'test-engine-only'}
const document={getElementById:el,createElement:element,visibilityState:'visible'}
const window={addEventListener(){}}
const env={navigator,document,window,isSecureContext:true,setTimeout,clearTimeout,devicePixelRatio:1,
  requestAnimationFrame:cb=>cb(),ArrayBuffer,Uint8Array}
const ctx=vm.createContext(env)
vm.runInContext(script,ctx)
async function click(id){await el(id).listeners.click();assert.equal(el(id).disabled,false)}
await click('environment');assert.match(el('env').textContent,/fr-CA/)
await click('devices');assert.match(el('deviceOut').textContent,/API недоступен/)
await click('rtc');assert.match(el('rtcOut').textContent,/стенда/)
el('lab').checked=true;await click('rtc');assert.match(el('rtcOut').textContent,/отсутствует/)
await click('gl1');assert.match(el('glOut1').textContent,/контекст не получен/)
await click('gl2');assert.match(el('glOut2').textContent,/контекст не получен/)
await click('gpu');assert.match(el('gpuOut').textContent,/не предоставлен/)
navigator.gpu={requestAdapter:async()=>null}
await click('gpu');assert.match(el('gpuOut').textContent,/не получен/)
navigator.mediaDevices={enumerateDevices:async()=>[{kind:'audioinput',label:'secret-device',deviceId:'never-leak'},{kind:'videoinput',label:''}]}
await click('devices');assert.doesNotMatch(el('deviceOut').textContent,/secret-device|never-leak/)
assert.equal(JSON.parse(el('deviceOut').textContent)['Микрофоны']['С метками'],1)
const voice={localService:true,lang:'fr-CA',name:'secret-voice-id'}
window.speechSynthesis=env.speechSynthesis={getVoices:()=>[voice],speak:u=>{assert.equal(u.voice,voice);u.onend()}}
env.SpeechSynthesisUtterance=class{}
await click('voices');assert.doesNotMatch(el('voiceOut').textContent,/secret-voice-id/)
await click('speak');assert.match(el('voiceOut').textContent,/завершил/)
el('sample').getClientRects=()=>[{x:1,y:2,width:3,height:4}]
await click('rects');assert.equal(JSON.parse(el('geometry').textContent)['Уникальных наборов из 30'],1)
document.createElement=()=>({getContext:()=>({VENDOR:1,RENDERER:2,VERSION:3,SHADING_LANGUAGE_VERSION:4,
  MAX_TEXTURE_SIZE:5,NO_ERROR:0,getExtension:()=>null,getSupportedExtensions:()=>['sample'],
  getParameter:key=>key===5?2048:'fake-engine',getError:()=>0})})
for(const i of [1,2]){
  await click('gl'+i)
  const data=JSON.parse(el('glOut'+i).textContent)
  assert.equal(data['Лимиты'].MAX_TEXTURE_SIZE,2048)
  assert.equal(data['Расширенные сведения'],'Недоступны')
}
env.GPUTextureUsage={RENDER_ATTACHMENT:1,COPY_SRC:2}
env.GPUBufferUsage={COPY_DST:3,MAP_READ:4};env.GPUMapMode={READ:1}
el('scene').getContext=()=>({configure(){},getCurrentTexture:()=>({createView(){}})})
const pixels=new Uint8Array(320*180*4)
let draws=0
const device={createShaderModule:()=>({}),createRenderPipelineAsync:async()=>({}),createCommandEncoder:()=>({
  beginRenderPass:()=>({setPipeline(){},draw(n){assert.equal(n,3);draws++},end(){}}),
  copyTextureToBuffer(){},finish(){}}),queue:{submit(){}},destroy(){},
  createBuffer:()=>({mapAsync:async()=>{},getMappedRange:()=>pixels.buffer,unmap(){},destroy(){}})}
navigator.gpu={getPreferredCanvasFormat:()=>'bgra8unorm',
  requestAdapter:async()=>({info:{vendor:'fictional'},limits:{maxTextureDimension2D:8192},features:['sample'],requestDevice:async()=>device})}
await click('gpu');assert.match(el('gpuOut').textContent,/не подтверждены/)
pixels[(90*320+160)*4+1]=255;pixels[(90*320+160)*4+3]=255
await click('gpu');assert.match(el('gpuOut').textContent,/Проверены пиксели/);assert.equal(draws,2)
assert.equal(el('scene').hidden,false)
console.log('PASS · offline DOM fixtures only · no browser, real adapter, devices, ICE or network')
