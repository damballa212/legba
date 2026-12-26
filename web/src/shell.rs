use super::*;
const NAV: [(&str, &str); 6] = [
    (
        "Resumen",
        "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
    ),
    (
        "Conversaciones",
        "M20 15a3 3 0 0 1-3 3H9l-6 4V6q0-3 3-3h11q3 0 3 3zM7 9h9M7 13h5",
    ),
    ("Actividad", "M2 12h5l3-8 4 16 3-8h5"),
    (
        "Conexiones",
        "M9 14l6-6M8 9l-4 4a5 5 0 0 0 7 7l4-4M16 15l4-4a5 5 0 0 0-7-7l-4 4",
    ),
    (
        "Proveedores",
        "M12 2 3 7v10l9 5 9-5V7zM3 7l9 5 9-5M12 12v10",
    ),
    (
        "Ajustes",
        "M3 7h10m4 0h4M3 17h4m4 0h10M13 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0M7 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0",
    ),
];
pub fn layout(p: Panel) -> impl IntoView {
    let light = RwSignal::new(
        window()
            .local_storage()
            .ok()
            .flatten()
            .and_then(|s| s.get_item("quip.theme").ok().flatten())
            .is_some_and(|t| t == "light"),
    );
    let theme = move |_| {
        light.update(|v| *v = !*v);
        if let Ok(Some(storage)) = window().local_storage() {
            let _ = storage.set_item(
                "quip.theme",
                if light.get_untracked() {
                    "light"
                } else {
                    "dark"
                },
            );
        }
    };
    let filter = RwSignal::new(0usize);
    let expanded = RwSignal::new(None);
    view! {
        <div id="layout" class:light=move ||light.get()>
            <aside>
                <div class="brand">{mark()}"Quip"</div>
                <nav>{NAV.into_iter().enumerate().map(|(i,(name,d))|view!{
                    {(i==3).then(||view!{<div class="section">"Configuración"</div>})}
                    <button class:selected=move ||p.page.get()==name on:click=move |_|p.navigate(name)>{icon(d)}{name}</button>
                }).collect_view()}</nav>
                <div class="foot"><div class="flex"><i class="dot" class:off=move||!yes(&p.data.get()["running"])></i>{move||if yes(&p.data.get()["running"]){"Servicio activo"}else{"Servicio detenido"}}</div>
                <small>{move||if yes(&p.data.get()["public"]){"Vinculación pública"}else{"Instancia privada"}}</small></div>
            </aside>
            <main>
                <header class="flex"><b>"Quip"</b><span>"/"</span>{move||p.page.get()}
                    <button class="right flat" title="Actualizar" aria-label="Actualizar" on:click=move |_|p.act(json!({"op":"snapshot"}))>{icon("M20 11a8 8 0 1 0-2 7M20 4v7h-7")}</button>
                    <button class="flat" title="Cambiar tema" aria-label="Cambiar tema" on:click=theme>{icon("M21 12a9 9 0 1 1-9-9 9 9 0 0 0 9 9Z")}</button>
                    <button class="logout" on:click=move |_|p.act(json!({"op":"logout"}))>"Salir"</button>
                </header>
                <section>{move||{
                    let data=p.data.get();
                    if data.is_null(){return view!{<p>"Cargando configuración…"</p>}.into_any()}
                    if !yes(&data["ready"]){return settings::page(p,"Inicio",&data).into_any()}
                    match p.page.get(){
                        "Conversaciones"=>chats::page(p,&data,filter,expanded).into_any(),
                        "Resumen"=>overview(p,&data).into_any(),
                        "Actividad"=>activity(p,&data).into_any(),
                        page=>settings::page(p,page,&data).into_any()
                    }
                }}</section>
            </main>
            {move||{let v=p.dialog.get();(!v.is_null()).then(||invite(p,v))}}
        </div>
    }
}
fn overview(p: Panel, data: &Value) -> impl IntoView {
    let cfg = &data["settings"];
    let links = data["links"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let active = links.iter().filter(|v| yes(&v["active"])).count();
    let services = [
        ("Telegram", yes(&cfg["TELEGRAM_BOT_TOKEN"]), "Conexiones"),
        ("Discord", yes(&cfg["DISCORD_BOT_TOKEN"]), "Conexiones"),
        ("Traducción", cfg["AI_ENABLED"] == "true", "Proveedores"),
    ];
    view! {
        <div class="bar"><div><h1>"Resumen"</h1><p>"Estado de la instancia al actualizar el panel."</p></div><button class="primary" on:click=move |_|p.modal()>"＋ Vincular chat"</button></div>
        <article class="card pad"><h2>"Servicio de traducción"</h2>
            <p>{if yes(&data["running"]){"Proceso en ejecución. Comprueba los tokens en Conexiones."}else{"El proceso se detuvo. Revisa los ajustes y vuelve a intentarlo."}}</p>
            {services.into_iter().map(|(name,ready,page)|view!{
                <div class="line"><strong>{name}</strong><span class="right">{if ready{"Configurado"}else{"Inactivo"}}</span><button on:click=move |_|p.navigate(page)>"Configurar"</button></div>
            }).collect_view()}
        </article>
        <article class="card pad"><h2>"Conversaciones vinculadas"</h2>
            <p>{format!("{} en total · {active} con traducción habilitada. Se necesitan un bot conectado y un proveedor activo para traducir.",links.len())}</p>
            <button on:click=move |_|p.navigate("Conversaciones")>"Ver conversaciones"</button>
        </article>
    }
}
fn activity(p: Panel, data: &Value) -> impl IntoView {
    let stats = data["stats"].as_array().cloned().unwrap_or_default();
    let total: i64 = stats.iter().map(|s| s[1].as_i64().unwrap_or(0)).sum();
    let failures: i64 = stats.iter().map(|s| s[2].as_i64().unwrap_or(0)).sum();
    let count = data["links"].as_array().map_or(0, Vec::len);
    view! {
        <div class="bar"><div><h1>{p.page.get_untracked()}</h1><p>"Últimas 24 horas · Datos agregados sin contenido de mensajes"</p></div><button class="primary" on:click=move |_|p.modal()>"＋ Vincular chat"</button></div>
        <div class="metrics">{[("Conversaciones",count as i64),("Traducciones",total),("Fallidas o rechazadas",failures)].into_iter().map(|(l,n)|view!{<div class="card pad"><small>{l}</small><h1>{n}</h1></div>}).collect_view()}</div>
        <article class="card pad"><h2>"Rendimiento por plataforma"</h2>
        {stats.is_empty().then(||view!{<p>"Todavía no se han registrado traducciones en este período."</p>})}
        {stats.into_iter().map(|s|view!{<div class="line"><strong>{text(&s[0])}</strong><span>{format!("{} aceptadas · {} fallos · {} ms en promedio",s[1],s[2],s[3])}</span></div>}).collect_view()}
        <p>"Los costes se consultan en el proveedor. Quip no estima importes sin datos de facturación."</p></article>
    }
}
fn invite(p: Panel, v: Value) -> impl IntoView {
    let url = text(&v["url"]);
    let telegram = v["platform"] == "telegram";
    let choose = yes(&v["choose"]);
    let cfg = p.data.get_untracked()["settings"].clone();
    view! {
        <div class="shade"><div class="card pad modal" role="dialog" aria-modal="true" aria-label="Vincular chat">
            <div class="bar"><h2>"Vincular chat"</h2><button aria-label="Cerrar" class="flat" on:click=move |_|p.dialog.set(Value::Null)>"✕"</button></div>
            {if choose{view!{
                <p>"Genera una invitación para un administrador. Caduca en 15 minutos y se puede usar una sola vez."</p>
                {["Telegram","Discord"].into_iter().map(|name|{
                    let ready=yes(&cfg[format!("{}_BOT_TOKEN",name.to_uppercase())]);
                    view!{<button class="choice" disabled=move||p.busy.get() on:click=move |_|if ready{p.act(json!({"op":"invite","platform":name.to_lowercase()}))}else{p.navigate("Conexiones")}>{chats::badge(name=="Telegram")}{name}<small class="right">{if ready{"Generar →"}else{"Configurar →"}}</small></button>}
                }).collect_view()}
            }.into_any()}else{view!{
                <p>{if telegram{"Abre el enlace como administrador y elige el grupo. Si Quip ya está dentro, usa el comando."}else{"Instala el bot y luego usa este comando en el canal elegido como administrador."}}</p>
                <img class="qr" src=text(&v["qr"]) alt="Código QR de invitación"/>
                <a class="primary" target="_blank" rel="noopener noreferrer" href=url>{if telegram{"Abrir Telegram ↗"}else{"Abrir Discord ↗"}}</a>
                <input aria-label="Comando de vinculación" readonly value=text(&v["command"])/>
                <small>"Usa el código en privado. Caduca en 15 minutos. Actualiza la lista después de vincular."</small>
            }.into_any()}}
        </div></div>
    }
}
