// Capture cases where expecting conventional ECS behavior would give the wrong answer.
import assert from 'node:assert/strict'
import { build } from 'esbuild'
import { writeFileSync, readFileSync } from 'node:fs'
const { outputFiles } = await build({
  entryPoints: ['src/index.ts'], platform: 'node', bundle: true, write: false, format: 'cjs'
})
const module = { exports: {} }
const { Component, Schema, System, SystemImpl, DrawSystemImpl, type, required, addComponent, createWorld, defineQuery,
  addEntity, removeEntity, disableComponent, removeComponent, stepWorld, stepWorldDraw, serializeWorld,
  deserializeWorld, SerialMode, deleteWorld, snapshot } = new Function('module','exports',outputFiles[0].text+';return module.exports')(module,module.exports)

class A extends Schema {}
type('number')(A.prototype,'n')
Component()(A)
class B extends Schema {}
Component()(B)
class C extends Schema {}
type('string')(C.prototype,'s')
required()(C.prototype,'s')
Component()(C)
let events = []
for(const [name,depth,query,base] of [['pair',0,[A,B],SystemImpl],['single',1,[A],SystemImpl],['draw',2,[A],DrawSystemImpl]]) {
  class S extends base {
    static depth = depth
    init(w,e) { events.push([name,'init',e]) }
    cleanup(w,e) { events.push([name,'cleanup',e,w(A,e).n]) }
    run(w,e) { events.push([name,'run',e]) }
    destroy() { events.push([name,'destroy']) }
  }
  System(...query)(S)
}
const q=defineQuery([A])
const all=defineQuery([])
const w=createWorld(100)
const record={}
for(let e=0;e<4;e++){
  addEntity(w)
  addComponent(w,B,e)
  addComponent(w,A,e,{n:e+0.5})
}
record.initial=events
events=[]
record.emptyFirst=[...all(w)]
removeComponent(w,A,1)
disableComponent(w,A,0)
record.pending=[q.has(w,1),q.peek(w),w.queryMap.get('A').dense.slice()]
stepWorldDraw(w)
record.afterDraw=w.queryMap.get('A').dense.slice()
addComponent(w,A,1,undefined,false)
removeEntity(w,2)
record.reuse=[addEntity(w)]
removeEntity(w,0)
record.reuse.push(addEntity(w))
stepWorld(w)
record.emptyAfter=[...all(w)]
record.leftovers=serializeWorld(SerialMode.JSON,w).residual
record.snapshot=snapshot(w)
record.events=events
addComponent(w,C,1,{s:'a'})
try {deserializeWorld(serializeWorld(SerialMode.JSON,w))} catch (error){record.jsonRequired=error.error?.message??error.message}
deleteWorld(w)
const path=new URL('reports/characterization.json',import.meta.url)
if(process.argv.includes('--record'))writeFileSync(path,JSON.stringify(record,null,2)+'\n')
else assert.deepEqual(record,JSON.parse(readFileSync(path,'utf8')))
