/** 设置页的五个分类；顺序即左侧导航顺序。 */
export type SettingsCategory = "account" | "capture" | "agent" | "digest" | "data";

export const settingsCategories: Array<{ id: SettingsCategory; label: string }> = [
  { id: "account", label: "账户与连接" },
  { id: "capture", label: "采集与规则" },
  { id: "agent", label: "Agent 与模型" },
  { id: "digest", label: "朝闻夕拾" },
  { id: "data", label: "数据与关于" },
];
