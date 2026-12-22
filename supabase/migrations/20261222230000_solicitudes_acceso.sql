-- Solicitar acceso a un proyecto (retoma el issue #57, que quedó para la "versión 2" cuando BranchBoard
-- no tenía servidor; ahora la solicitud viaja por aquí, como las invitaciones de #241).
--
-- Quien ya tiene acceso al repositorio en Unity VC (lo invitaron en Unity Cloud) pero todavía no está en
-- el equipo de BranchBoard ve "Solicitar acceso" en vez de un error. Líderes y Administradores la ven en
-- Usuarios y como notificación, y la aprueban eligiendo el rol (mismas reglas que `agregar_miembro`) o la
-- rechazan. Al aprobarla la persona pasa a `miembros` y la solicitud se borra.
--
--   * `estado_acceso_unity(org, repo)`: qué le pasa a quien pregunta con ese repositorio
--     (`sin_proyecto`, `miembro`, `pendiente` o `sin_solicitud`). Solo dice si existe un proyecto para
--     ese repositorio, nunca su nombre ni su equipo.
--   * `solicitar_acceso(org, repo, mensaje)` / `retirar_solicitud_acceso(org, repo)`: las de quien pide.
--     Una sola solicitud por persona y proyecto.
--   * `aprobar_solicitud_acceso(proyecto, usuario, rol)` / `rechazar_solicitud_acceso(proyecto, usuario)`:
--     Líderes y Administradores; el rol se revisa con `privado.puede_asignar`.
-- Las solicitudes las leen solo Líderes y Administradores del proyecto (tienen el correo).

create table public.solicitudes_acceso (
    proyecto_id    uuid not null references public.proyectos (id) on delete cascade,
    usuario_id     uuid not null references public.perfiles (id) on delete cascade,
    correo         text not null,
    nombre         text not null default '',
    apellido       text not null default '',
    mensaje        text not null default '' check (length(mensaje) <= 500),
    solicitado_en  timestamptz not null default now(),
    primary key (proyecto_id, usuario_id)
);
comment on table public.solicitudes_acceso is
    'Personas que pidieron entrar a un proyecto y esperan que un Líder o Administrador las apruebe.';

alter table public.solicitudes_acceso enable row level security;
revoke all on public.solicitudes_acceso from anon, authenticated;
grant select on public.solicitudes_acceso to authenticated;

create policy solicitudes_acceso_leer on public.solicitudes_acceso
    for select to authenticated
    using (privado.mi_rol(proyecto_id) in ('Administrador', 'Líder'));

-- El proyecto de un repositorio de Unity VC (o null).
create function privado.proyecto_de_repo(p_org text, p_repo text)
returns uuid
language sql stable security definer
set search_path = ''
as $$
    select id from public.proyectos where unity_org = trim(p_org) and unity_repo = trim(p_repo);
$$;
revoke execute on function privado.proyecto_de_repo(text, text) from public, anon;
grant execute on function privado.proyecto_de_repo(text, text) to authenticated;

create function public.estado_acceso_unity(p_org text, p_repo text)
returns text
language plpgsql stable security definer
set search_path = ''
as $$
declare
    v_proyecto uuid := privado.proyecto_de_repo(p_org, p_repo);
begin
    if auth.uid() is null then
        raise exception 'Inicia sesión en BranchBoard' using errcode = '42501';
    end if;
    if v_proyecto is null then
        return 'sin_proyecto';
    end if;
    if exists (select 1 from public.miembros where proyecto_id = v_proyecto and usuario_id = auth.uid()) then
        return 'miembro';
    end if;
    if exists (select 1 from public.solicitudes_acceso where proyecto_id = v_proyecto and usuario_id = auth.uid()) then
        return 'pendiente';
    end if;
    return 'sin_solicitud';
end;
$$;

create function public.solicitar_acceso(p_org text, p_repo text, p_mensaje text default '')
returns void
language plpgsql security definer
set search_path = ''
as $$
declare
    v_proyecto uuid := privado.proyecto_de_repo(p_org, p_repo);
    v_perfil public.perfiles%rowtype;
begin
    if auth.uid() is null then
        raise exception 'Inicia sesión en BranchBoard' using errcode = '42501';
    end if;
    if v_proyecto is null then
        raise exception 'Ese repositorio todavía no usa BranchBoard';
    end if;
    if exists (select 1 from public.miembros where proyecto_id = v_proyecto and usuario_id = auth.uid()) then
        raise exception 'Ya estás en el equipo de este proyecto';
    end if;
    select * into v_perfil from public.perfiles where id = auth.uid();
    insert into public.solicitudes_acceso (proyecto_id, usuario_id, correo, nombre, apellido, mensaje)
    values (v_proyecto, auth.uid(), v_perfil.correo, coalesce(v_perfil.nombre, ''), coalesce(v_perfil.apellido, ''),
            left(trim(coalesce(p_mensaje, '')), 500))
    on conflict (proyecto_id, usuario_id) do update set mensaje = excluded.mensaje;
end;
$$;

create function public.retirar_solicitud_acceso(p_org text, p_repo text)
returns void
language sql security definer
set search_path = ''
as $$
    delete from public.solicitudes_acceso
    where proyecto_id = privado.proyecto_de_repo(p_org, p_repo) and usuario_id = auth.uid();
$$;

create function public.aprobar_solicitud_acceso(p_proyecto uuid, p_usuario uuid, p_rol public.rol)
returns void
language plpgsql security definer
set search_path = ''
as $$
declare
    v_actor public.rol := privado.mi_rol(p_proyecto);
begin
    if v_actor is null or not privado.puede_asignar(v_actor, null, p_rol) then
        raise exception 'No tienes permiso para dar ese rol' using errcode = '42501';
    end if;
    if not exists (select 1 from public.solicitudes_acceso where proyecto_id = p_proyecto and usuario_id = p_usuario) then
        raise exception 'Esa solicitud ya no existe';
    end if;
    insert into public.miembros (proyecto_id, usuario_id, rol, agregado_por)
    values (p_proyecto, p_usuario, p_rol, auth.uid())
    on conflict (proyecto_id, usuario_id) do nothing;
    delete from public.solicitudes_acceso where proyecto_id = p_proyecto and usuario_id = p_usuario;
end;
$$;

create function public.rechazar_solicitud_acceso(p_proyecto uuid, p_usuario uuid)
returns void
language plpgsql security definer
set search_path = ''
as $$
begin
    if coalesce(privado.mi_rol(p_proyecto)::text, '') not in ('Administrador', 'Líder') then
        raise exception 'No tienes permiso para rechazar solicitudes' using errcode = '42501';
    end if;
    delete from public.solicitudes_acceso where proyecto_id = p_proyecto and usuario_id = p_usuario;
end;
$$;

revoke execute on function
    public.estado_acceso_unity(text, text),
    public.solicitar_acceso(text, text, text),
    public.retirar_solicitud_acceso(text, text),
    public.aprobar_solicitud_acceso(uuid, uuid, public.rol),
    public.rechazar_solicitud_acceso(uuid, uuid)
from public, anon;
grant execute on function
    public.estado_acceso_unity(text, text),
    public.solicitar_acceso(text, text, text),
    public.retirar_solicitud_acceso(text, text),
    public.aprobar_solicitud_acceso(uuid, uuid, public.rol),
    public.rechazar_solicitud_acceso(uuid, uuid)
to authenticated;
