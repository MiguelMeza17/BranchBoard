-- Pruebas de solicitar acceso a un proyecto (migración 20261222230000_solicitudes_acceso.sql).
--
-- Corren contra el proyecto de PRUEBAS dentro de una transacción que se deshace al final. Cómo correrlas:
--   npx supabase@3 db query --remote --yes --file supabase/tests/05_solicitudes_acceso.test.sql
-- La última consulta devuelve las líneas TAP y `fallidas` (tiene que ser 0).
--
-- Cuentas: A (Administrador de P), L (Líder de P), B (Desarrollador de P), S y T (sin equipo, piden entrar).
-- P es el proyecto del repositorio de Unity VC `org-prueba` / `Repo/Repo`.

begin;
create extension if not exists pgtap with schema extensions;
set local search_path = public, extensions;

create temp table _o (clave text primary key, valor text);
grant all on _o to authenticated, anon;

create function pg_temp.intentar(sql text) returns text language plpgsql as $$
begin
    execute sql;
    return 'ok';
exception when others then
    return sqlstate;
end;
$$;
grant execute on function pg_temp.intentar(text) to authenticated, anon;
create function pg_temp.o(c text) returns text language sql as $$ select valor from _o where clave = c $$;
grant execute on function pg_temp.o(text) to authenticated, anon;
create function pg_temp.como(id text) returns void language sql as $$
    select set_config('request.jwt.claims', format('{"sub":"%s","role":"authenticated"}', id), true);
$$;
grant execute on function pg_temp.como(text) to authenticated, anon;

insert into auth.users (id, email, email_confirmed_at, aud, role) values
    ('a0000000-0000-4000-8000-000000000001', 'a@prueba.branchboard', now(), 'authenticated', 'authenticated'),
    ('b0000000-0000-4000-8000-000000000002', 'b@prueba.branchboard', now(), 'authenticated', 'authenticated'),
    ('d0000000-0000-4000-8000-000000000004', 'l@prueba.branchboard', now(), 'authenticated', 'authenticated'),
    ('e0000000-0000-4000-8000-000000000005', 's@prueba.branchboard', now(), 'authenticated', 'authenticated'),
    ('f0000000-0000-4000-8000-000000000006', 't@prueba.branchboard', now(), 'authenticated', 'authenticated');

insert into public.proyectos (id, nombre, unity_org, unity_repo, creado_por) values
    ('99000000-0000-4000-8000-000000000099', 'Proyecto P', 'org-prueba', 'Repo/Repo', 'a0000000-0000-4000-8000-000000000001');
insert into public.miembros (proyecto_id, usuario_id, rol) values
    ('99000000-0000-4000-8000-000000000099', 'a0000000-0000-4000-8000-000000000001', 'Administrador'),
    ('99000000-0000-4000-8000-000000000099', 'd0000000-0000-4000-8000-000000000004', 'Líder'),
    ('99000000-0000-4000-8000-000000000099', 'b0000000-0000-4000-8000-000000000002', 'Desarrollador');
insert into _o values ('p', '99000000-0000-4000-8000-000000000099');

select no_plan();
create temp table _r (n serial, linea text);

set local role authenticated;

-- ---------------------------------------------------------------- S y T piden entrar
select pg_temp.como('e0000000-0000-4000-8000-000000000005');
insert into _o values ('s_estado_otro_repo', public.estado_acceso_unity('org-prueba', 'Otro/Otro'));
insert into _o values ('s_estado_antes', public.estado_acceso_unity('org-prueba', 'Repo/Repo'));
insert into _o values ('s_pide_otro_repo', pg_temp.intentar($q$select public.solicitar_acceso('org-prueba', 'Otro/Otro')$q$));
insert into _o values ('s_pide', pg_temp.intentar($q$select public.solicitar_acceso('org-prueba', 'Repo/Repo', '  Soy del equipo de arte  ')$q$));
insert into _o values ('s_pide_otra_vez', pg_temp.intentar($q$select public.solicitar_acceso('org-prueba', 'Repo/Repo', 'Otra vez')$q$));
insert into _o values ('s_estado_despues', public.estado_acceso_unity('org-prueba', 'Repo/Repo'));
insert into _o values ('s_lee_solicitudes', (select count(*)::text from public.solicitudes_acceso));
insert into _o values ('s_ve_proyecto', (select count(*)::text from public.proyectos));
insert into _o values ('s_se_aprueba', pg_temp.intentar(format(
    'select public.aprobar_solicitud_acceso(%L, %L, %L)', pg_temp.o('p'), 'e0000000-0000-4000-8000-000000000005', 'Administrador')));
insert into _o values ('s_escribe_directo', pg_temp.intentar(format(
    $q$insert into public.solicitudes_acceso (proyecto_id, usuario_id, correo) values (%L, 'e0000000-0000-4000-8000-000000000005', 'x@x.co')$q$, pg_temp.o('p'))));

select pg_temp.como('f0000000-0000-4000-8000-000000000006');
insert into _o values ('t_pide', pg_temp.intentar($q$select public.solicitar_acceso('org-prueba', 'Repo/Repo')$q$));
insert into _o values ('t_retira', pg_temp.intentar($q$select public.retirar_solicitud_acceso('org-prueba', 'Repo/Repo')$q$));
insert into _o values ('t_estado_tras_retirar', public.estado_acceso_unity('org-prueba', 'Repo/Repo'));
insert into _o values ('t_pide_de_nuevo', pg_temp.intentar($q$select public.solicitar_acceso('org-prueba', 'Repo/Repo')$q$));

-- ---------------------------------------------------------------- B (Desarrollador) no ve ni aprueba
select pg_temp.como('b0000000-0000-4000-8000-000000000002');
insert into _o values ('b_lee', (select count(*)::text from public.solicitudes_acceso));
insert into _o values ('b_aprueba', pg_temp.intentar(format(
    'select public.aprobar_solicitud_acceso(%L, %L, %L)', pg_temp.o('p'), 'e0000000-0000-4000-8000-000000000005', 'Tester')));
insert into _o values ('b_rechaza', pg_temp.intentar(format(
    'select public.rechazar_solicitud_acceso(%L, %L)', pg_temp.o('p'), 'f0000000-0000-4000-8000-000000000006')));
insert into _o values ('b_estado', public.estado_acceso_unity('org-prueba', 'Repo/Repo'));
insert into _o values ('b_pide', pg_temp.intentar($q$select public.solicitar_acceso('org-prueba', 'Repo/Repo')$q$));

-- ---------------------------------------------------------------- L (Líder): ve, no da Líder, aprueba a S
select pg_temp.como('d0000000-0000-4000-8000-000000000004');
insert into _o values ('l_lee', (select count(*)::text from public.solicitudes_acceso));
insert into _o values ('l_ve_mensaje', (select mensaje from public.solicitudes_acceso where usuario_id = 'e0000000-0000-4000-8000-000000000005'));
insert into _o values ('l_ve_correo', (select correo from public.solicitudes_acceso where usuario_id = 'e0000000-0000-4000-8000-000000000005'));
insert into _o values ('l_da_lider', pg_temp.intentar(format(
    'select public.aprobar_solicitud_acceso(%L, %L, %L)', pg_temp.o('p'), 'e0000000-0000-4000-8000-000000000005', 'Líder')));
insert into _o values ('l_aprueba_s', pg_temp.intentar(format(
    'select public.aprobar_solicitud_acceso(%L, %L, %L)', pg_temp.o('p'), 'e0000000-0000-4000-8000-000000000005', 'Desarrollador')));
insert into _o values ('l_aprueba_s_otra_vez', pg_temp.intentar(format(
    'select public.aprobar_solicitud_acceso(%L, %L, %L)', pg_temp.o('p'), 'e0000000-0000-4000-8000-000000000005', 'Desarrollador')));

-- ---------------------------------------------------------------- A rechaza a T
select pg_temp.como('a0000000-0000-4000-8000-000000000001');
insert into _o values ('a_rechaza_t', pg_temp.intentar(format(
    'select public.rechazar_solicitud_acceso(%L, %L)', pg_temp.o('p'), 'f0000000-0000-4000-8000-000000000006')));
insert into _o values ('a_lee_despues', (select count(*)::text from public.solicitudes_acceso));

select pg_temp.como('e0000000-0000-4000-8000-000000000005');
insert into _o values ('s_estado_aprobada', public.estado_acceso_unity('org-prueba', 'Repo/Repo'));
select pg_temp.como('f0000000-0000-4000-8000-000000000006');
insert into _o values ('t_estado_rechazada', public.estado_acceso_unity('org-prueba', 'Repo/Repo'));

set local role anon;
select set_config('request.jwt.claims', '{"role":"anon"}', true);
insert into _o values ('anon_lee', pg_temp.intentar('select 1 from public.solicitudes_acceso'));
insert into _o values ('anon_pide', pg_temp.intentar($q$select public.solicitar_acceso('org-prueba', 'Repo/Repo')$q$));
insert into _o values ('anon_estado', pg_temp.intentar($q$select public.estado_acceso_unity('org-prueba', 'Repo/Repo')$q$));
reset role;

insert into _o values ('s_rol_final',
    (select rol::text from public.miembros where usuario_id = 'e0000000-0000-4000-8000-000000000005'));
insert into _o values ('t_es_miembro',
    (select count(*)::text from public.miembros where usuario_id = 'f0000000-0000-4000-8000-000000000006'));

insert into _r (linea) select is(pg_temp.o('s_estado_otro_repo'), 'sin_proyecto', 'un repositorio sin proyecto dice sin_proyecto');
insert into _r (linea) select is(pg_temp.o('s_estado_antes'), 'sin_solicitud', 'quien no es del equipo y no pidió: sin_solicitud');
insert into _r (linea) select is(pg_temp.o('s_pide_otro_repo'), 'P0001', 'no se pide acceso a un repositorio sin proyecto');
insert into _r (linea) select is(pg_temp.o('s_pide'), 'ok', 'quien no es del equipo pide acceso');
insert into _r (linea) select is(pg_temp.o('s_pide_otra_vez'), 'ok', 'pedir otra vez actualiza la misma solicitud');
insert into _r (linea) select is(pg_temp.o('s_estado_despues'), 'pendiente', 'tras pedir, su estado es pendiente');
insert into _r (linea) select is(pg_temp.o('s_lee_solicitudes'), '0', 'quien pide no lee las solicitudes (traen correos)');
insert into _r (linea) select is(pg_temp.o('s_ve_proyecto'), '0', 'pedir acceso no deja ver el proyecto');
insert into _r (linea) select is(pg_temp.o('s_se_aprueba'), '42501', 'nadie se aprueba a sí mismo');
insert into _r (linea) select is(pg_temp.o('s_escribe_directo'), '42501', 'nadie escribe solicitudes directo');
insert into _r (linea) select is(pg_temp.o('t_pide'), 'ok', 'otra persona también pide');
insert into _r (linea) select is(pg_temp.o('t_retira'), 'ok', 'quien pidió puede retirar su solicitud');
insert into _r (linea) select is(pg_temp.o('t_estado_tras_retirar'), 'sin_solicitud', 'tras retirarla vuelve a sin_solicitud');
insert into _r (linea) select is(pg_temp.o('t_pide_de_nuevo'), 'ok', 'puede volver a pedir');
insert into _r (linea) select is(pg_temp.o('b_lee'), '0', 'un Desarrollador no ve las solicitudes');
insert into _r (linea) select is(pg_temp.o('b_aprueba'), '42501', 'un Desarrollador no aprueba');
insert into _r (linea) select is(pg_temp.o('b_rechaza'), '42501', 'un Desarrollador no rechaza');
insert into _r (linea) select is(pg_temp.o('b_estado'), 'miembro', 'un miembro ve su estado como miembro');
insert into _r (linea) select is(pg_temp.o('b_pide'), 'P0001', 'un miembro no pide acceso');
insert into _r (linea) select is(pg_temp.o('l_lee'), '2', 'el Líder ve las solicitudes');
insert into _r (linea) select is(pg_temp.o('l_ve_mensaje'), 'Otra vez', 'el mensaje llega limpio y actualizado');
insert into _r (linea) select is(pg_temp.o('l_ve_correo'), 's@prueba.branchboard', 'la solicitud trae el correo de la cuenta');
insert into _r (linea) select is(pg_temp.o('l_da_lider'), '42501', 'el Líder no aprueba dando el rol de Líder');
insert into _r (linea) select is(pg_temp.o('l_aprueba_s'), 'ok', 'el Líder aprueba como Desarrollador');
insert into _r (linea) select is(pg_temp.o('l_aprueba_s_otra_vez'), 'P0001', 'una solicitud ya aprobada no existe');
insert into _r (linea) select is(pg_temp.o('a_rechaza_t'), 'ok', 'el Administrador rechaza');
insert into _r (linea) select is(pg_temp.o('a_lee_despues'), '0', 'aprobadas y rechazadas se borran');
insert into _r (linea) select is(pg_temp.o('s_estado_aprobada'), 'miembro', 'la aprobada ya es miembro');
insert into _r (linea) select is(pg_temp.o('s_rol_final'), 'Desarrollador', 'entra con el rol que eligió quien aprobó');
insert into _r (linea) select is(pg_temp.o('t_estado_rechazada'), 'sin_solicitud', 'la rechazada vuelve a sin_solicitud');
insert into _r (linea) select is(pg_temp.o('t_es_miembro'), '0', 'la rechazada no entra');
insert into _r (linea) select is(pg_temp.o('anon_lee'), '42501', 'sin sesión no se leen solicitudes');
insert into _r (linea) select is(pg_temp.o('anon_pide'), '42501', 'sin sesión no se pide acceso');
insert into _r (linea) select is(pg_temp.o('anon_estado'), '42501', 'sin sesión no se consulta el estado');

insert into _r (linea) select * from finish();

select string_agg(linea, E'\n' order by n) as tap,
       count(*) filter (where linea like 'not ok%') as fallidas
from _r;

rollback;
