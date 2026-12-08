import assert from 'node:assert/strict';
import { build } from 'vite';

const llamadas=[];
let respuesta;
let lectura=[];
globalThis.window=Object.assign(new EventTarget(),{__TAURI_INTERNALS__:{invoke:async(comando,args)=>{
  llamadas.push({comando,args});
  if(comando==='eliminar_checkin'){
    if(respuesta instanceof Error)throw respuesta;
    return respuesta;
  }
  if(comando==='listar_commits')return lectura;
  return [];
}}});
const bundle=await build({configFile:false,logLevel:'silent',build:{write:false,minify:false,lib:{entry:'src/store/useStore.ts',formats:['es']}}});
const codigo=(Array.isArray(bundle)?bundle[0]:bundle).output.find(c=>c.type==='chunk'&&c.isEntry).code;
const {useStore}=await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
const get=useStore.getState;
const tarea={id:'T-1',titulo:'Prueba',eliminada:false,creado_por:'otro@example.test',rama_asociada:'/main/dev/T-1',estado:'en producción'};
const commit=n=>({id:`C-${n}`,tarea_id:tarea.id,hash:String(n),mensaje:`Cambio ${n}`,autor:'autor@example.test',fecha:'2026-12-07'});
const anteriores=[commit(128),commit(129)];
function preparar(rol,email='autor@example.test'){
  const usuario={email,nombre:'Prueba',apellido:'',rol,fecha_alta:'2026-12-07'};
  useStore.setState({proyectoActual:'Prueba',currentEmail:email,usuarios:[usuario],tareas:[tarea],commits:[...anteriores],eliminandoCheckin:false});
  llamadas.length=0;
}
for(const rol of ['Desarrollador','Tester','Colaborador externo']){
  preparar(rol,'otro@example.test');
  await assert.rejects(get().eliminarCheckin(tarea.id,'129'),/autor/);
  assert.equal(llamadas.length,0);
  preparar(rol);
  await assert.rejects(get().eliminarCheckin(tarea.id,'128'),/posteriores/);
  assert.equal(llamadas.length,0);
  respuesta=new Error('Unity rechaza este check-in');
  await assert.rejects(get().eliminarCheckin(tarea.id,'129'),/Unity rechaza/);
  assert.deepEqual(get().commits,anteriores,'un rechazo no oculta check-ins');
  assert.equal(get().eliminandoCheckin,false);
}
for(const rol of ['Líder','Administrador']){
  preparar(rol,'gestor@example.test');respuesta=[commit(128)];
  await get().eliminarCheckin(tarea.id,'129');
  assert.deepEqual(llamadas[0],{comando:'eliminar_checkin',args:{tareaId:tarea.id,hash:'129',confirmacion:'eliminar'}});
  assert.deepEqual(get().commits.map(c=>c.hash),['128']);
}
preparar('Desarrollador');
let completar;respuesta=new Promise(r=>{completar=r;});
const borrando=get().eliminarCheckin(tarea.id,'129');
assert.deepEqual(get().commits,anteriores,'espera al resultado real');
await assert.rejects(get().eliminarCheckin(tarea.id,'129'),/curso/);
await assert.rejects(get().hacerCheckin('/main/dev/T-1',{titulo:'Otro',descripcion:'',tipo:'Scripting'}),/eliminación/);
completar([commit(128)]);await borrando;
assert.equal(llamadas.length,1,'no hay doble envío ni check-in concurrente desde la UI');
respuesta=[];await get().eliminarCheckin(tarea.id,'128');assert.deepEqual(get().commits,[]);
preparar('Administrador');
let resolverLectura;lectura=new Promise(r=>{resolverLectura=r;});
const leyendo=get().cargarCommits();
respuesta=[commit(128)];await get().eliminarCheckin(tarea.id,'129');
resolverLectura(anteriores);await leyendo;
assert.deepEqual(get().commits.map(c=>c.hash),['128'],'una lectura anterior no resucita el check-in borrado');
preparar('Administrador');
let finalizar;respuesta=new Promise(r=>{finalizar=r;});
const anterior=get().eliminarCheckin(tarea.id,'129');
useStore.setState({proyectoActual:'Otro',revisionEquipo:get().revisionEquipo+1});
finalizar([]);await anterior;
assert.deepEqual(get().commits,anteriores,'una respuesta tardía no cambia otro proyecto');
console.log('OK: permisos, orden, rechazo, confirmación IPC, espera real, doble envío, concurrencia y cambio de proyecto.');
