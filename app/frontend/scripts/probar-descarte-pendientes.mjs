import assert from 'node:assert/strict';
import {build} from 'vite';
const rama='/main/dev/T-1';
const archivos=[{ruta:'Assets/A.cs',estado:'CH'},{ruta:'Assets/B.cs',estado:'AD'}];
const llamadas=[];let respuesta;let lectura;
globalThis.window=Object.assign(new EventTarget(),{__TAURI_INTERNALS__:{invoke:async(comando,args)=>{
  llamadas.push({comando,args});
  if(comando==='descartar_pendientes'){if(respuesta instanceof Error)throw respuesta;return respuesta;}
  if(comando==='cambios_pendientes')return lectura;
  return [];
}}});
const bundle=await build({configFile:false,logLevel:'silent',build:{write:false,minify:false,lib:{entry:'src/store/useStore.ts',formats:['es']}}});
const codigo=(Array.isArray(bundle)?bundle[0]:bundle).output.find(c=>c.type==='chunk'&&c.isEntry).code;
const {useStore}=await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
const get=useStore.getState;
const tarea={id:'T-1',tipo:'Scripting',titulo:'Prueba',estado:'en producción',asignado_a:'dev@example.test',rama_asociada:rama,eliminada:false};
const plan=(todos=false)=>({id:'plan-opaco',tarea_id:tarea.id,rama,todos,archivos:todos?archivos:[archivos[0]]});
const resultado=(restantes,error=null)=>({pendientes:{rama_actual:rama,en_rama_esperada:true,archivos:restantes.map(a=>a.ruta),archivos_detallados:restantes,actividad:[]},error});
function preparar(rol='Desarrollador',email='dev@example.test'){
  useStore.setState({proyectoActual:'Prueba',proyectoLocal:null,currentEmail:email,usuarios:[{email,rol,nombre:'Prueba',apellido:'',fecha_alta:'2026-12-08'}],tareas:[tarea],ramaWorkspace:rama,cambiosSinCheckin:{[rama]:2},archivosPendientes:{[rama]:archivos},descartandoPendientes:false,checkinEnCurso:false,eliminandoCheckin:false});llamadas.length=0;
}
for(const rol of ['Desarrollador','Tester','Colaborador externo']){
  preparar(rol,'ajeno@example.test');await assert.rejects(get().descartarPendientes(plan()),/responsable/);assert.equal(llamadas.length,0);
  preparar(rol);respuesta=new Error('El archivo cambió');
  await assert.rejects(get().descartarPendientes(plan()),/archivo cambió/);
  assert.equal(get().cambiosSinCheckin[rama],2,'un error no simula el descarte');
  respuesta=resultado([archivos[1]]);await get().descartarPendientes(plan());
  assert.deepEqual(llamadas.at(-1),{comando:'descartar_pendientes',args:{planId:'plan-opaco',confirmacion:'descartar'}});
  assert.equal(get().cambiosSinCheckin[rama],1);assert.deepEqual(get().archivosPendientes[rama],[archivos[1]]);
}
for(const rol of ['Líder','Administrador']){preparar(rol,'gestor@example.test');respuesta=resultado([]);await get().descartarPendientes(plan(true));assert.equal(get().cambiosSinCheckin[rama],0);}
preparar();useStore.setState({ramaWorkspace:'/main/dev/otra'});await assert.rejects(get().descartarPendientes(plan()),/workspace/);assert.equal(llamadas.length,0);
preparar();let terminar;respuesta=new Promise(r=>{terminar=r;});
const operacion=get().descartarPendientes(plan());
assert.equal(get().cambiosSinCheckin[rama],2,'espera al backend');
await assert.rejects(get().descartarPendientes(plan()),/curso/);
await assert.rejects(get().hacerCheckin(rama,{titulo:'Cambio',descripcion:'',tipo:'Scripting'}),/descarte/);
terminar(resultado([archivos[1]]));await operacion;assert.equal(llamadas.length,1);
preparar();respuesta=resultado([archivos[1]],'Un archivo quedó bloqueado');
await assert.rejects(get().descartarPendientes(plan(true)),/bloqueado/);
assert.equal(get().cambiosSinCheckin[rama],1,'un fallo parcial muestra lo que realmente queda');
preparar();let resolverLectura;lectura=new Promise(r=>{resolverLectura=r;});
const leyendo=get().refrescarRamaWorkspace();respuesta=resultado([]);await get().descartarPendientes(plan(true));
resolverLectura(resultado(archivos).pendientes);await leyendo;assert.equal(get().cambiosSinCheckin[rama],0,'una lectura anterior no resucita los descartados');
preparar();let completar;respuesta=new Promise(r=>{completar=r;});const anterior=get().descartarPendientes(plan());
useStore.setState({proyectoActual:'Otro',revisionEquipo:get().revisionEquipo+1});completar(resultado([]));await anterior;
assert.equal(get().cambiosSinCheckin[rama],2,'no contamina otro proyecto');
console.log('OK: archivo/todos, permisos, errores y parcial, contadores reales, doble envío, concurrencia, lecturas tardías y cambio de proyecto.');
