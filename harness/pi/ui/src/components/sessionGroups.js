// Display grouping only. Never substitute these paths for session ownership,
// project links, source reads, or the workspace sent to MCP.
export function displayPath(session) {
  const raw = session.workspace_path || "";
  const path = raw.replaceAll("\\", "/").replace(/\/+$/, "") || raw;
  if (session.agent_product !== "workbuddy" || session.project_id?.startsWith("local:")) return path;
  const build = path.match(/^(.+)\/\.workbuddy\/builds\/.+$/i);
  if (build) return build[1];
  const temporary = path.match(/^(.*\/WorkBuddy)\/\d{4}(?:-\d{2}){5}$/i);
  return temporary?.[1] ?? path;
}

function locationKey(session, path) {
  const explicit = session.project_id?.startsWith("local:") ? session.project_id : null;
  // Do not case-fold POSIX paths or use just the final directory name.
  const normalized = /^[a-z]:\//i.test(path) || path.startsWith("//") ? path.toLowerCase() : path;
  return JSON.stringify([session.origin_machine_id || "", explicit || normalized || session.project_id || ""]);
}

export function sidebarGroups(listed, personal) {
  const projects = new Map();
  const threads = new Map();
  const ordered = personal ? [...listed].sort((a, b) =>
    (b.last_active_at || 0) - (a.last_active_at || 0) || a.session_id.localeCompare(b.session_id)) : listed;
  for (const session of ordered) {
    const key = personal ? locationKey(session, displayPath(session))
      : session.project_id || session.workspace_path || [session.origin_machine_id, session.project_label].join("/");
    const thread = session.native_thread_id && JSON.stringify([
      session.origin_machine_id, session.agent_product, session.project_id || session.workspace_path, session.native_thread_id,
    ]);
    if (thread && threads.has(thread)) {
      threads.get(thread).push(session);
      continue;
    }
    if (!projects.has(key)) projects.set(key, []);
    const segments = [session];
    projects.get(key).push(segments);
    if (thread) threads.set(thread, segments);
  }
  return projects;
}
