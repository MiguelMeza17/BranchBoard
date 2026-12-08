//! Borrado de un único check-in, siempre sobre la cabeza real de su rama.
//! Unity VC es la fuente de verdad; nunca se autoriza con el autor de la caché.
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::db::{commits, tareas};
use crate::error::{Error, Resultado};
use crate::modelo::{normalizar_email, Rol};
use crate::servidor::Changeset;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlanEliminarCheckin {
    pub tarea_id: String,
    pub changeset: i64,
    pub titulo: String,
    pub autor: String,
    pub rama: String,
}

/// La implementación real consulta Unity y ejecuta `cm changeset delete`.
/// En pruebas se sustituye el transporte, manteniendo estas reglas y SQLite.
pub trait RepositorioCheckins {
    fn listar(&self, rama: &str) -> Resultado<Vec<Changeset>>;
    fn comprobar_borrable(&self, rama: &str, changeset: i64) -> Resultado<()>;
    fn eliminar(&self, changeset: i64) -> Resultado<()>;
}

pub fn preparar(
    c: &Connection,
    usuario: &str,
    rol: Rol,
    tarea_id: &str,
    hash: &str,
    repo: &impl RepositorioCheckins,
) -> Resultado<PlanEliminarCheckin> {
    if usuario.trim().is_empty() {
        return Err(Error::SinPermiso);
    }
    let changeset = hash
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| Error::Validacion("El número de check-in no es válido".into()))?;
    let tarea = tareas::obtener(c, tarea_id)?;
    if tarea.eliminada {
        return Err(Error::Validacion("La tarea está en la Papelera".into()));
    }
    let rama = tarea
        .rama_asociada
        .filter(|r| r.starts_with("/main/dev/"))
        .ok_or_else(|| {
            Error::Validacion("Solo se pueden eliminar check-ins de una rama de tarea".into())
        })?;
    let lista = repo.listar(&rama)?;
    let cs = lista
        .iter()
        .find(|cs| cs.changeset_id == changeset)
        .ok_or_else(|| {
            Error::Validacion("El check-in ya no existe en esta rama. Actualiza la lista.".into())
        })?;
    if !rol.es_lider_o_admin() && normalizar_email(&cs.owner) != normalizar_email(usuario) {
        return Err(Error::SinPermiso);
    }
    if lista.iter().map(|cs| cs.changeset_id).max() != Some(changeset) {
        return Err(Error::Validacion(
            "Primero elimina los check-ins posteriores de esta rama".into(),
        ));
    }
    repo.comprobar_borrable(&rama, changeset)?;
    Ok(PlanEliminarCheckin {
        tarea_id: tarea.id,
        changeset,
        titulo: crate::checkins::separar_comentario(cs.comment.as_deref().unwrap_or_default()).0,
        autor: cs.owner.clone(),
        rama,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn eliminar(
    c: &Connection,
    usuario: &str,
    rol: Rol,
    tarea_id: &str,
    hash: &str,
    confirmacion: &str,
    repo: &impl RepositorioCheckins,
) -> Resultado<Vec<commits::Commit>> {
    if confirmacion.trim().to_lowercase() != "eliminar" {
        return Err(Error::Validacion("Escribe eliminar para confirmar".into()));
    }
    // Repite la consulta de autor/cabeza/bloqueos aunque ya se abriera el diálogo.
    let plan = preparar(c, usuario, rol, tarea_id, hash, repo)?;
    repo.eliminar(plan.changeset)?;
    // Solo se cambia la caché después del éxito de Unity, nunca de forma optimista.
    c.execute(
        "DELETE FROM commits WHERE tarea_id = ?1 AND hash = ?2",
        rusqlite::params![plan.tarea_id, plan.changeset.to_string()],
    )?;
    commits::de_tarea(c, tarea_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{tareas::Tarea, Db};
    use crate::modelo::TipoTarea;
    use std::cell::{Cell, RefCell};

    const AUTOR: &str = "autor@example.test";
    struct Remoto {
        lista: RefCell<Vec<Changeset>>,
        borrados: RefCell<Vec<i64>>,
        fallo: Cell<bool>,
        bloqueado: Cell<bool>,
    }
    impl RepositorioCheckins for Remoto {
        fn listar(&self, _: &str) -> Resultado<Vec<Changeset>> {
            Ok(self.lista.borrow().clone())
        }
        fn comprobar_borrable(&self, _: &str, _: i64) -> Resultado<()> {
            if self.bloqueado.get() {
                Err(Error::Validacion(
                    "Check-in compartido o workspace en la rama".into(),
                ))
            } else {
                Ok(())
            }
        }
        fn eliminar(&self, changeset: i64) -> Resultado<()> {
            if self.fallo.get() {
                return Err(Error::Cm(
                    "Unity impide borrar un check-in con dependencias".into(),
                ));
            }
            self.borrados.borrow_mut().push(changeset);
            self.lista
                .borrow_mut()
                .retain(|cs| cs.changeset_id != changeset);
            Ok(())
        }
    }
    fn escenario() -> (Db, Remoto) {
        let db = Db::en_memoria().unwrap();
        let mut tarea = Tarea::nueva(
            "T-1",
            "Prueba",
            TipoTarea::Scripting,
            "creador@example.test",
            "2026-12-07",
        );
        tarea.rama_asociada = Some("/main/dev/T-1-prueba".into());
        tareas::insertar(db.conexion(), &tarea).unwrap();
        let lista = [128, 129]
            .into_iter()
            .map(|n| Changeset {
                changeset_id: n,
                owner: AUTOR.into(),
                date: "2026-12-07T19:00:00Z".into(),
                comment: Some(format!("Check-in {n}")),
                parent_changeset_id: Some(n - 1),
            })
            .collect::<Vec<_>>();
        crate::checkins::guardar_changesets(db.conexion(), "T-1", &lista).unwrap();
        (
            db,
            Remoto {
                lista: RefCell::new(lista),
                borrados: RefCell::new(vec![]),
                fallo: Cell::new(false),
                bloqueado: Cell::new(false),
            },
        )
    }
    #[test]
    fn todos_solo_sus_checkins_y_gestores_cualquiera() {
        for rol in Rol::TODOS {
            let (db, remoto) = escenario();
            let c = db.conexion();
            let ajeno = preparar(c, "ajeno@example.test", *rol, "T-1", "129", &remoto);
            assert_eq!(ajeno.is_ok(), rol.es_lider_o_admin());
            assert!(preparar(c, AUTOR, *rol, "T-1", "129", &remoto).is_ok());
            assert!(preparar(c, AUTOR, *rol, "T-1", "128", &remoto).is_err());
            assert!(remoto.borrados.borrow().is_empty(), "preparar nunca borra");
        }
    }
    #[test]
    fn autor_real_prevalece_sobre_cache_manipulada() {
        let (db, remoto) = escenario();
        db.conexion()
            .execute("UPDATE commits SET autor = 'falso@example.test'", [])
            .unwrap();
        assert!(matches!(
            eliminar(
                db.conexion(),
                "falso@example.test",
                Rol::Desarrollador,
                "T-1",
                "129",
                "eliminar",
                &remoto
            ),
            Err(Error::SinPermiso)
        ));
        assert!(remoto.borrados.borrow().is_empty());
        assert_eq!(commits::de_tarea(db.conexion(), "T-1").unwrap().len(), 2);
    }
    #[test]
    fn revalida_orden_al_confirmar_y_no_modifica_si_falla_unity() {
        let (db, remoto) = escenario();
        let c = db.conexion();
        preparar(c, AUTOR, Rol::Desarrollador, "T-1", "129", &remoto).unwrap();
        let mut siguiente = remoto.lista.borrow()[1].clone();
        siguiente.changeset_id = 130;
        remoto.lista.borrow_mut().push(siguiente);
        assert!(eliminar(
            c,
            AUTOR,
            Rol::Desarrollador,
            "T-1",
            "129",
            "eliminar",
            &remoto
        )
        .is_err());
        remoto.lista.borrow_mut().pop();
        remoto.bloqueado.set(true);
        assert!(eliminar(
            c,
            AUTOR,
            Rol::Desarrollador,
            "T-1",
            "129",
            "eliminar",
            &remoto
        )
        .is_err());
        remoto.bloqueado.set(false);
        remoto.fallo.set(true);
        assert!(eliminar(
            c,
            AUTOR,
            Rol::Desarrollador,
            "T-1",
            "129",
            "eliminar",
            &remoto
        )
        .is_err());
        assert_eq!(commits::de_tarea(c, "T-1").unwrap().len(), 2);
        assert!(remoto.borrados.borrow().is_empty());
    }
    #[test]
    fn borra_uno_y_habilita_el_anterior_sin_borrar_la_tarea() {
        let (db, remoto) = escenario();
        let c = db.conexion();
        assert!(eliminar(c, AUTOR, Rol::Tester, "T-1", "129", "", &remoto).is_err());
        let restantes = eliminar(c, AUTOR, Rol::Tester, "T-1", "129", "eliminar", &remoto).unwrap();
        assert_eq!(
            restantes
                .iter()
                .map(|c| c.hash.as_str())
                .collect::<Vec<_>>(),
            ["128"]
        );
        assert!(eliminar(c, AUTOR, Rol::Tester, "T-1", "129", "eliminar", &remoto).is_err());
        eliminar(c, AUTOR, Rol::Tester, "T-1", "128", "eliminar", &remoto).unwrap();
        assert_eq!(*remoto.borrados.borrow(), [129, 128]);
        assert!(!tareas::obtener(c, "T-1").unwrap().eliminada);
    }
    #[test]
    fn rechaza_papelera_sin_rama_y_hashes_invalidos() {
        let (db, remoto) = escenario();
        let c = db.conexion();
        for hash in ["0", "-1", "cs:129", "129@otro", ""] {
            assert!(preparar(c, AUTOR, Rol::Administrador, "T-1", hash, &remoto).is_err());
        }
        let mut tarea = tareas::obtener(c, "T-1").unwrap();
        tarea.eliminada = true;
        tareas::actualizar(c, &tarea).unwrap();
        assert!(preparar(c, AUTOR, Rol::Administrador, "T-1", "129", &remoto).is_err());
        tarea.eliminada = false;
        tarea.rama_asociada = Some("/main/dev".into());
        tareas::actualizar(c, &tarea).unwrap();
        assert!(preparar(c, AUTOR, Rol::Administrador, "T-1", "129", &remoto).is_err());
        assert!(remoto.borrados.borrow().is_empty());
    }
}
