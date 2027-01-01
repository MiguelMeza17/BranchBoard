# Agente de ayuda (a futuro)

> **Estado: idea a futuro, no implementado.** Este documento reserva el lugar y va juntando el material para cuando se construya.

## Qué es

Un **agente dentro de BranchBoard que enseña y responde dudas** sobre cómo funciona la app y el flujo de ramas: qué significa cada pantalla, cada color, cada línea, y por qué las cosas funcionan como funcionan. La idea es que alguien que no es muy técnico pueda preguntarle ("¿qué es este recuadro gris?", "¿por qué mi rama cuelga de dev?") en vez de buscar en la documentación de diseño.

## Por qué existe este documento

**Decisión (2026-10-31): la interfaz no lleva textos explicativos.** Las pantallas muestran solo lo necesario (nombres y datos), para no cargar la vista. Todo lo que *explica* —lo que antes iba en descripciones de página o en los recuadros que aparecen al pasar el mouse— se mueve aquí, como **base de conocimiento del agente**.

Regla para quien toque la interfaz: si un texto *explica* algo (en vez de mostrar un dato), no va en pantalla; va en este documento, en la sección de su pantalla.

- **Dato** (sí va en pantalla): nombre de la rama, título de la tarea, estado, fecha de fusión, a qué tarea corrige.
- **Explicación** (va aquí): qué es `dev`, por qué una rama es gris, qué pasa al hacer click en algo, cómo leer el diagrama.

## Base de conocimiento

### Branches

Textos que estaban en pantalla y se quitaron:

- **Descripción de la página**: "Árbol de ascendencia de ramas — `main` y `dev` como líneas de tiempo; las ramas abiertas cuelgan del presente de `dev`, coloreadas por estado."
- **`main`**: "Rama principal."
- **`dev`**: "Rama de integración (estado actual). Cada recuadro gris de su línea es una tarea que ya se fusionó; las ramas abiertas trabajan sobre este `dev`."
- **Punto donde nace `dev`**: "Aquí nace `dev`, desde `main`."
- **Ocultar historial**: "Click en `main` o en `dev` para ocultar su historial. Con el historial oculto: 'Historial oculto (N). Click para mostrarlo'."

Explicaciones que el agente debería poder dar (salen de lo conversado al diseñar la pantalla; el diseño completo está en [FRONTEND.md](./FRONTEND.md), entrada "Branches"):

- **¿Por qué `main` y `dev` son una línea y no un solo recuadro?** Una rama es siempre la misma rama: cada merge la hace avanzar a un estado nuevo, pero sigue siendo ella. La línea es su historia, de izquierda (pasado) a derecha (presente).
- **¿Qué son los recuadros grises?** Pasado. En la línea de `main`, estados anteriores de `main` (por ejemplo `main/dev`: el `dev` que ya se fusionó y ahora es parte de `main`). En la línea de `dev`, tareas que ya se fusionaron en `dev`.
- **¿Por qué todas las ramas abiertas cuelgan del final de `dev`?** Cada rama nace de `dev` tal como estaba en ese momento (como sacar una fotocopia). Cuando otra rama se fusiona, `dev` crece y las ramas que ya existían no reciben ese cambio solas: se quedan con su copia hasta que alguien traiga `dev` a su rama. Eso es normal y a propósito (nadie te cambia el código mientras trabajas). Pero al fusionarse, una rama se une con *todo* `dev`, sin importar de dónde nació; por eso el diagrama muestra a `dev` avanzando y a las ramas abiertas trabajando frente a su presente.
- **¿Conviene actualizar mi rama con `dev`?** Sí, de vez en cuando y sí o sí antes de mandarla a revisión: entre más crece `dev` sin traerlo, más diferencias se acumulan y más probable es tener conflictos (en Unity, escenas y prefabs son los que más duelen).
- **¿Por qué una corrección (ej. T-211) no cuelga de la tarea que corrige?** Testing revisa tareas ya terminadas y fusionadas en `dev`; la rama de la original ya se cerró. Por eso la corrección es una tarea nueva que sale de `dev`, con su propio número, y solo guarda una referencia ("Corrige T-101").
- **¿Por qué unas líneas son más gruesas?** Entre más arriba en el árbol, más cambios trae la conexión: `main`–`main` es la más gruesa, luego `main`→`dev`, luego `dev`→tarea, y cada nivel de subtarea más delgado.
- **¿Por qué algunas líneas van punteadas y moviéndose?** Son las de tareas "En producción": alguien está trabajando en ellas ahora mismo.
- **¿Por qué en los recuadros solo sale el número de la tarea?** Es corto, nunca se corta y su forma (`T-101` → `T-101-1`) ya dice quién es hija de quién. El nombre completo, el título y el estado salen al pasar el mouse.

### Tarea roja (check-ins directos en `main` o `dev`, #225)

Explicaciones que el agente debería poder dar (diseño en [FRONTEND.md](./FRONTEND.md#tarea-roja-check-ins-directos-en-main-o-dev-225) y [BACKEND.md](./BACKEND.md#tarea-roja-por-check-ins-directos-en-main-o-dev-issue-225)):

- **¿Por qué apareció una tarea en rojo que nadie creó?** Alguien hizo check-in directo en `dev` (o en `main`) desde Plastic o `cm`, sin pasar por BranchBoard. Unity Cloud no deja bloquear esas ramas, así que BranchBoard no lo puede impedir, pero lo ve en el servidor y crea la tarea para que no se pierda. La etiqueta `⚠ En dev · cs:…` dice en qué rama y en qué check-ins están esos cambios.
- **¿Por qué es un problema?** En `dev` solo debería entrar trabajo revisado, por el merge de una tarea. Un check-in directo se salta la revisión y queda mezclado con lo de todos.
- **¿Qué hago con ella?** Es una tarea normal: se trabaja, se puede mandar a revisión. Lo que la saca de rojo es que un Líder o el Administrador pulse **"Trasladar a una rama"**: BranchBoard crea la rama de la tarea, le pasa esos cambios y los quita de `dev`. Desde ahí sigue el camino de siempre y los cambios vuelven a `dev` cuando se autorice su merge.
- **¿Por qué no puedo autorizar el merge?** Porque los cambios todavía están solo en `dev`, no en la rama de la tarea: no habría nada que mergear. Primero hay que trasladarlos.
- **¿Por qué solo Líder o Administrador?** Trasladar hace un check-in en `dev` (el que quita los cambios), y eso es lo único que BranchBoard deja hacer en `dev` fuera de un merge.
- **Hice check-in en `dev` sin querer, ¿se perdió mi trabajo?** No. Sigue en la tarea roja y, al trasladarla, queda en su propia rama.

### Alerta de cambios en una rama ajena (#111)

- **¿Por qué me sale un aviso rojo arriba?** Tu workspace está en `main`, `dev` o en la rama de otra persona, y tienes cambios ahí (sin check-in, o un check-in tuyo reciente). No se borró nada: el aviso es para que te cambies a la rama de tu tarea antes de seguir. Si el cambio ya quedó en otra rama, se puede llevar a la tuya con "Mover cambios entre ramas".

### Archivos de una tarea y paso a revisión

- "Enviar" en la sección Archivos guarda el archivo en la carpeta del proyecto **de ese equipo**. Para que lo vea el resto del equipo hay que usar "Enviar cambios".
- Un script se puede editar antes de enviarlo ("Editar"; "Comentar" pone o quita `//`). Cambia la copia que va al proyecto, no el archivo elegido. Lo que ya está en Assets se edita en Unity o en su editor de código.
- Un audio `.mp3` u `.ogg` recortado se guarda en `.wav`. El video no se recorta.
- Un modelo se ve gris si no aparecen sus texturas: hay que asignarlas junto con él o ponerlas cerca.
- Una tarea sin ningún envío propio no va a revisión. Traer cambios de `dev` o de otra tarea no cuenta; lo unido desde sus subtareas sí.

### Usuarios

Textos que estaban en pantalla y se quitaron:

- **Crear usuario**: "Pásale a la persona su correo. También tienes que compartirle la carpeta del proyecto en Drive/OneDrive y el repositorio en Unity VC."

Explicaciones que el agente debería poder dar:

- **¿Por qué un usuario dice "Pendiente de confirmar"?** Su fila no tiene firma (por ejemplo, alguien la escribió a mano en el archivo). Lo que crean o cambian el Administrador o un Líder ya queda firmado; una fila sin firma no entra hasta que el Administrador la confirme.
- **Creé el usuario pero no puede abrir el proyecto.** Crear el usuario no le da acceso a la carpeta de Drive/OneDrive ni al repositorio de Unity VC: eso se comparte aparte.
- **¿Qué rol le doy en Unity Cloud?** Se invita desde el Dashboard de Unity con el correo de su cuenta de Unity. Líder, Desarrollador, Tester y Colaborador externo van con el rol de proyecto que da lectura y escritura (no el de administrador, que también permite borrar el repositorio); en la organización, rol Usuario. Después la persona acepta la invitación, instala Unity Version Control e inicia sesión con su cuenta de Unity. Detalle en [SEGURIDAD.md](./SEGURIDAD.md#rol-en-unity-cloud-según-el-rol-en-branchboard-2026-11-12).
- **¿Qué es el punto azul en Usuarios?** Hay un usuario nuevo o un cambio de rol que no has visto; se apaga al entrar.

### Avance

Textos que se quitaron de la pantalla:

- **Título "Burndown del sprint"**: ahora la gráfica lleva solo el nombre del sprint o del backlog.

Explicaciones que el agente debería poder dar:

- **¿Qué muestra la gráfica?** Cuántas tareas faltan día a día (lo que se conoce como *burndown*: la línea "se quema" hacia 0 a medida que se terminan tareas). En un backlog sube un escalón cuando entra una tarea nueva y baja cuando se cierra una.
- **¿Qué es la línea "Ideal"?** (solo sprints) El ritmo parejo que terminaría todas las tareas justo el último día del sprint. Si la línea real va por encima, vas atrasado.
- **¿Qué es la "Proyección" y el "Cierre estimado"?** Siguen el ritmo de los días que ya pasaron hasta llegar a 0. En un sprint se calcula con una recta que mejor se ajusta a lo ya hecho; en un backlog, con las tareas terminadas en las últimas 4 semanas, y supone que no entran tareas nuevas.
- **¿Qué es "General"?** El avance de todo el proyecto: suma las tareas de todos los sprints y backlogs. No es un backlog donde se guarden tareas; por eso tiene su botón aparte y es lo primero que se ve al entrar a Avance. Solo llega a 0 cuando ya no queda ninguna tarea abierta en ningún sprint ni backlog.

### Carpeta compartida (acceso y Ajustes)

- **¿Para qué es?** Todos los cambios del equipo (tareas, usuarios, mensajes…) viajan entre las máquinas como archivos en una carpeta de Drive/OneDrive compartida con todo el equipo. Sin ella no se puede guardar ningún cambio, por eso se pide al entrar por primera vez a un proyecto en cada equipo.
- **Soy el Administrador, ¿qué carpeta elijo?** Crea una carpeta para el proyecto dentro de tu Drive/OneDrive (ej. `OneDrive\MiJuego-BranchBoard`), elígela y después compártela con todo el equipo desde Drive/OneDrive (con permiso de edición). BranchBoard deja dentro el archivo `branchboard-proyecto.json`, que la identifica como la carpeta de ese proyecto.
- **No soy el Administrador, ¿qué carpeta elijo?** La que te compartió el Administrador, ya agregada a tu Drive/OneDrive y sincronizada en tu equipo (en OneDrive: "Agregar acceso directo a Mis archivos"). Cada persona la tiene en una ruta distinta; lo que importa es que sea la misma carpeta.
- **Me dice "todavía no es la de ningún proyecto".** Elegiste una carpeta sin `branchboard-proyecto.json`: no es la que compartió el Administrador, o Drive/OneDrive todavía no terminó de bajarla. Espera a que sincronice y vuelve a elegirla.
- **Me dice "es de otro proyecto".** Esa carpeta es la de otro proyecto de BranchBoard; elige la de este.
- **Moví mi carpeta de OneDrive.** Cámbiala en Ajustes → Carpeta compartida.
- **¿Qué hace "Compactar eventos (+30 días)"?** (solo Administrador) Junta en un solo archivo firmado (`ops/snapshot_<fecha>.json`) todos los eventos de más de 30 días y borra los archivos sueltos antiguos para que `ops/` no crezca sin límite. Nunca corre solo: úsalo cuando el equipo haya sincronizado hace poco. Si alguien lleva más de 30 días sin abrir la app o entra en una máquina nueva, su base local se reconstruye partiendo del último snapshot más los eventos recientes.

### Ajustes → Proyecto

- **Nombre del proyecto**: "Solo cambia el nombre en BranchBoard; el repositorio de Unity VC conserva el suyo."

### Perfil

- **Enviar mensaje**: "Le llega como notificación en la campana 🔔." No es un chat: es un aviso suelto.

