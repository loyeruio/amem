import { randomUUID } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

function goalMessage(goals) {
  const active = goals.filter((goal) => goal.status === "active");
  if (!active.length) return;
  return {
    message: {
      customType: "amem-goals",
      content: [{ type: "text", text: `<agent_goals>\n${active.map((goal) => `- ${goal.title}`).join("\n")}\n</agent_goals>` }],
      display: false,
      details: { goals: active },
    },
  };
}

export default function piWorkbenchExtension(pi) {
  const goalFile = join(process.env.PI_CODING_AGENT_DIR || process.cwd(), "goals.json");
  let goals = [];
  try {
    const saved = JSON.parse(readFileSync(goalFile, "utf8"));
    if (Array.isArray(saved)) goals = saved;
  } catch (error) {
    if (error.code !== "ENOENT") console.error(`Unable to load goals: ${error.message}`);
  }
  const publishGoals = () => {
    writeFileSync(goalFile, `${JSON.stringify(goals, null, 2)}\n`, "utf8");
    pi.sendMessage({
      customType: "goal_update",
      content: [{ type: "text", text: JSON.stringify(goals) }],
      display: false,
      details: { goals },
    });
  };
  const command = (name, description, handler) => pi.registerCommand(name, {
    description,
    handler: async (args, ctx) => {
      const result = handler(args);
      publishGoals();
      ctx.ui.notify(result, "info");
    },
  });

  command("goal_create", "Create a persistent agent goal", (title) => {
    if (!title.trim()) return "Usage: /goal_create <goal>";
    const goal = { id: randomUUID(), title: title.trim(), status: "active", created_at: Date.now() };
    goals.push(goal);
    return `Goal created: ${goal.title}`;
  });
  command("goal_list", "List agent goals", () => goals.length
    ? goals.map((goal) => `${goal.status === "active" ? "●" : "○"} ${goal.title} (${goal.id})`).join("\n")
    : "No goals");
  command("goal_delete", "Delete a goal by id", (id) => {
    const index = goals.findIndex((goal) => goal.id === id.trim());
    if (index < 0) return `Goal not found: ${id}`;
    goals.splice(index, 1);
    return `Goal deleted: ${id}`;
  });
  command("goal_pause", "Pause a goal by id", (id) => {
    const goal = goals.find((item) => item.id === id.trim());
    if (!goal) return `Goal not found: ${id}`;
    goal.status = "paused";
    return `Goal paused: ${goal.title}`;
  });
  command("goal_resume", "Resume a goal by id", (id) => {
    const goal = goals.find((item) => item.id === id.trim());
    if (!goal) return `Goal not found: ${id}`;
    goal.status = "active";
    return `Goal resumed: ${goal.title}`;
  });
  command("goal_tick", "Inject active goals for the next autonomous step", () => {
    const active = goals.filter((goal) => goal.status === "active");
    if (!active.length) return "No active goals";
    pi.sendUserMessage(`Continue these goals with one concrete next step:\n${active.map((goal) => `- ${goal.title}`).join("\n")}`);
    return `Scheduled ${active.length} goal(s)`;
  });
  command("watcher_status", "Show passive memory watcher status", () => "Passive session collection and Wiki watching are managed by the amem daemon.");
  command("amem_status", "Show amem integration status", () => `amem Pi bridge active; ${goals.filter((goal) => goal.status === "active").length} active goal(s)`);

  pi.on("before_agent_start", () => goalMessage(goals));
}
