-- Sacar una tarea de la Papelera es de Líder o Administrador, igual que en `identidad/permisos.rs`
-- (regla de #247: tipos en `permisos_evento` → solo esos roles). `comentar_tarea` no va aquí: lo puede
-- mandar cualquier miembro.

insert into privado.permisos_evento (tipo, roles) values
    ('restaurar_tarea', '{Administrador,Líder}');
