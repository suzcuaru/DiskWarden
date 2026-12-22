"use client";

import { useCallback, useEffect, useMemo, useState } from "react";

type Role = "admin" | "operator" | "viewer";
type User = { id: string; username: string; role: Role };
type Page = "overview" | "computers" | "computer" | "enroll" | "audit" | "users";

const TOKEN_KEY = "dwm_token";

function fmtBytes(n: number | undefined | null): string {
  if (!n || n <= 0) return "—";
  const units = ["Б", "КБ", "МБ", "ГБ", "ТБ", "ПБ"];
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v >= 100 ? 0 : v >= 10 ? 1 : 2)} ${units[i]}`;
}

function fmtTime(ms: number | undefined | null): string {
  if (!ms) return "—";
  return new Date(ms).toLocaleString("ru-RU", { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

async function req(path: string, method = "GET", body?: unknown): Promise<any> {
  const token = typeof window !== "undefined" ? localStorage.getItem(TOKEN_KEY) : null;
  const res = await fetch(`/api${path}`, {
    method,
    headers: {
      ...(body !== undefined ? { "Content-Type": "application/json" } : {}),
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  let data: any = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = { error: text || `HTTP ${res.status}` };
  }
  if (!res.ok) {
    if (res.status === 401 && token) localStorage.removeItem(TOKEN_KEY);
    throw new Error(data?.error || `HTTP ${res.status}`);
  }
  return data;
}

export default function DwmApp() {
  const [booting, setBooting] = useState(true);
  const [user, setUser] = useState<User | null>(null);
  const [page, setPage] = useState<Page>("overview");
  const [search, setSearch] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  const [overview, setOverview] = useState<any>(null);
  const [agents, setAgents] = useState<any[]>([]);
  const [detail, setDetail] = useState<any>(null);
  const [selectedId, setSelectedId] = useState("");
  const [audit, setAudit] = useState<any[]>([]);
  const [tokens, setTokens] = useState<any[]>([]);
  const [users, setUsers] = useState<any[]>([]);

  // login form
  const [username, setUsername] = useState("admin");
  const [password, setPassword] = useState("");

  // forms
  const [enrollGroup, setEnrollGroup] = useState("");
  const [enrollNote, setEnrollNote] = useState("");
  const [enrollTtl, setEnrollTtl] = useState(24);
  const [cmdMethod, setCmdMethod] = useState("GET");
  const [cmdPath, setCmdPath] = useState("/api/v1/overview");
  const [cmdBody, setCmdBody] = useState("{}");
  const [newUser, setNewUser] = useState({ username: "", password: "", role: "viewer" });

  const loadMe = useCallback(async () => {
    const token = localStorage.getItem(TOKEN_KEY);
    if (!token) {
      setBooting(false);
      return;
    }
    try {
      const me = await req("/auth/me");
      setUser(me.user);
    } catch {
      localStorage.removeItem(TOKEN_KEY);
      setUser(null);
    } finally {
      setBooting(false);
    }
  }, []);

  useEffect(() => {
    loadMe();
  }, [loadMe]);

  const loadPage = useCallback(async () => {
    if (!user) return;
    try {
      if (page === "overview") {
        setOverview(await req("/overview"));
      } else if (page === "computers") {
        const res = await req("/agents");
        setAgents(res.agents || []);
        setOverview(await req("/overview"));
      } else if (page === "computer" && selectedId) {
        setDetail(await req(`/agents/${selectedId}`));
      } else if (page === "enroll") {
        const res = await req("/enroll-tokens");
        setTokens(res.tokens || []);
      } else if (page === "audit") {
        const res = await req("/audit?limit=200");
        setAudit(res.events || []);
      } else if (page === "users") {
        if (user.role !== "admin") {
          setError("Раздел доступен только администратору");
          setUsers([]);
          return;
        }
        const res = await req("/users");
        setUsers(res.users || []);
      }
    } catch (e: any) {
      setError(e.message || String(e));
    }
  }, [user, page, selectedId]);

  useEffect(() => {
    if (!user) return;
    setError("");
    loadPage();
  }, [user, page, selectedId, loadPage]);

  useEffect(() => {
    if (!user) return;
    const id = setInterval(() => {
      loadPage();
    }, 5000);
    return () => clearInterval(id);
  }, [user, loadPage]);

  async function doLogin(e: React.FormEvent) {
    e.preventDefault();
    setError("");
    try {
      const res = await req("/auth/login", "POST", { username, password });
      localStorage.setItem(TOKEN_KEY, res.token);
      setUser(res.user);
      setPassword("");
      setPage("overview");
    } catch (err: any) {
      setError(err.message || String(err));
    }
  }

  async function doLogout() {
    try {
      await req("/auth/logout", "POST", {});
    } catch {
      /* ignore */
    }
    localStorage.removeItem(TOKEN_KEY);
    setUser(null);
    setDetail(null);
    setOverview(null);
    setPage("overview");
  }

  async function openAgent(id: string) {
    setSelectedId(id);
    setDetail(null);
    setPage("computer");
  }

  async function createEnroll(e: React.FormEvent) {
    e.preventDefault();
    setError("");
    setNotice("");
    try {
      const res = await req("/enroll-tokens", "POST", { group: enrollGroup, note: enrollNote, ttlHours: enrollTtl });
      setNotice(`Код создан: ${res.token}`);
      setEnrollGroup("");
      setEnrollNote("");
      loadPage();
    } catch (err: any) {
      setError(err.message || String(err));
    }
  }

  async function sendCommand(e: React.FormEvent) {
    e.preventDefault();
    setError("");
    setNotice("");
    let parsed: unknown = {};
    try {
      parsed = cmdBody.trim() ? JSON.parse(cmdBody) : {};
    } catch {
      setError("Тело команды должно быть корректным JSON");
      return;
    }
    try {
      await req(`/agents/${selectedId}/commands`, "POST", { method: cmdMethod, path: cmdPath, body: parsed });
      setNotice(`Команда ${cmdMethod} ${cmdPath} поставлена в очередь`);
      loadPage();
    } catch (err: any) {
      setError(err.message || String(err));
    }
  }

  async function createUser(e: React.FormEvent) {
    e.preventDefault();
    setError("");
    setNotice("");
    try {
      await req("/users", "POST", newUser);
      setNotice(`Пользователь ${newUser.username} создан`);
      setNewUser({ username: "", password: "", role: "viewer" });
      loadPage();
    } catch (err: any) {
      setError(err.message || String(err));
    }
  }

  function copy(text: string) {
    navigator.clipboard?.writeText(text).then(() => setNotice("Скопировано в буфер обмена")).catch(() => undefined);
  }

  const filteredAgents = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return agents;
    return agents.filter((a) =>
      [a.host, a.ip, a.group, a.os, a.version].some((v) => String(v || "").toLowerCase().includes(q)),
    );
  }, [agents, search]);

  if (booting) {
    return <div className="dwm-login"><div className="dwm-sub">Загрузка DWM…</div></div>;
  }

  if (!user) {
    return (
      <div className="dwm-login">
        <form className="dwm-login-card" onSubmit={doLogin}>
          <div className="dwm-logo" style={{ padding: 0 }}>
            <span className="dwm-logo-mark">DW</span>
            <span>
              DWM
              <small>DiskWarden Monitor</small>
            </span>
          </div>
          <div>
            <h1>Вход в центр управления</h1>
            <p>Локальная учётная запись сервера DWM</p>
          </div>
          {error && <div className="dwm-error">{error}</div>}
          <div className="dwm-field">
            <label>Логин</label>
            <input value={username} onChange={(e) => setUsername(e.target.value)} autoFocus autoComplete="username" />
          </div>
          <div className="dwm-field">
            <label>Пароль</label>
            <input type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="current-password" />
          </div>
          <button className="dwm-btn" type="submit">Войти</button>
          <p>Первый запуск: admin / пароль из DWM_ADMIN_PASSWORD (по умолчанию admin).</p>
        </form>
      </div>
    );
  }

  const canOperate = user.role !== "viewer";
  const nav: { id: Page; label: string; count?: number }[] = [
    { id: "overview", label: "Обзор" },
    { id: "computers", label: "Компьютеры", count: overview?.agentsTotal },
    { id: "enroll", label: "Подключение агентов" },
    { id: "audit", label: "Журнал" },
    ...(user.role === "admin" ? [{ id: "users" as Page, label: "Пользователи" }] : []),
  ];

  return (
    <div className="dwm-shell">
      <aside className="dwm-sidebar">
        <div className="dwm-logo">
          <span className="dwm-logo-mark">DW</span>
          <span className="dwm-logo-text">
            DWM
            <small>DiskWarden Monitor</small>
          </span>
        </div>
        {nav.map((item) => (
          <button
            key={item.id}
            className={`dwm-nav-btn ${page === item.id || (item.id === "computers" && page === "computer") ? "active" : ""}`}
            onClick={() => {
              setNotice("");
              setError("");
              setPage(item.id);
            }}
          >
            <span className="label-text">{item.label}</span>
            {item.count !== undefined && <span className="dwm-nav-count">{item.count}</span>}
          </button>
        ))}
      </aside>

      <div className="dwm-main">
        <header className="dwm-topbar">
          <div className="dwm-search">
            <input
              placeholder="Поиск по компьютерам: имя, IP, группа, ОС…"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              onFocus={() => page === "overview" && setPage("computers")}
            />
          </div>
          {overview && (overview.disksCritical > 0 || overview.disksWarning > 0) && (
            <span className={`dwm-badge ${overview.disksCritical > 0 ? "crit" : "warn"}`}>
              Требуют внимания: {overview.disksCritical + overview.disksWarning}
            </span>
          )}
          <div className="dwm-user">
            <span>{user.username}</span>
            <span className="dwm-role">{user.role}</span>
            <button className="dwm-btn secondary sm" onClick={doLogout}>Выйти</button>
          </div>
        </header>

        <main className="dwm-content">
          {error && <div className="dwm-error">{error}</div>}
          {notice && <div className="dwm-ok" onClick={() => setNotice("")}>{notice}</div>}

          {page === "overview" && (
            <OverviewPage overview={overview} onOpenAgent={openAgent} onAllAgents={() => setPage("computers")} />
          )}

          {page === "computers" && (
            <>
              <div className="dwm-page-head">
                <h1>Компьютеры</h1>
                <span className="dwm-sub">агенты DiskWarden, подключённые к DWM</span>
                <button className="dwm-btn secondary sm" onClick={loadPage}>Обновить</button>
              </div>
              <div className="dwm-panel">
                <table className="dwm-table">
                  <thead>
                    <tr>
                      <th>Статус</th>
                      <th>Имя</th>
                      <th>IP</th>
                      <th>Группа</th>
                      <th>ОС</th>
                      <th>Версия агента</th>
                      <th>Диски</th>
                      <th>Занятость</th>
                      <th>Последняя связь</th>
                    </tr>
                  </thead>
                  <tbody>
                    {filteredAgents.map((a) => (
                      <tr key={a.id} className="clickable" onClick={() => openAgent(a.id)}>
                        <td>
                          <span className={`dwm-badge ${a.online ? "ok" : "muted"}`}>
                            <span className={`dwm-dot ${a.online ? "on" : ""}`} />
                            {a.online ? "онлайн" : "офлайн"}
                          </span>
                        </td>
                        <td><b>{a.host || "(без имени)"}</b></td>
                        <td className="dwm-mono">{a.ip || "—"}</td>
                        <td>{a.group || "—"}</td>
                        <td>{a.os || "—"}</td>
                        <td className="dwm-mono">{a.version || "—"}</td>
                        <td>
                          {a.disksCritical > 0 && <span className="dwm-badge crit">{a.disksCritical} критично</span>}{" "}
                          {a.disksWarning > 0 && <span className="dwm-badge warn">{a.disksWarning} внимание</span>}{" "}
                          {a.disksCritical === 0 && a.disksWarning === 0 && <span className="dwm-badge ok">{a.disksGood}/{a.disksTotal} в норме</span>}
                        </td>
                        <td>{a.totalBytes > 0 ? Math.round(((a.totalBytes - a.freeBytes) / a.totalBytes) * 100) : "—"}%</td>
                        <td>{fmtTime(a.lastSeen)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
                {filteredAgents.length === 0 && (
                  <div className="dwm-empty">
                    {agents.length === 0
                      ? "Агентов пока нет. Создайте код подключения и укажите адрес этого сервера в DiskWarden → Настройки → Сервер DWM."
                      : "Ничего не найдено по запросу."}
                  </div>
                )}
              </div>
            </>
          )}

          {page === "computer" && detail && (
            <AgentPage
              detail={detail}
              canOperate={canOperate}
              onBack={() => setPage("computers")}
              onSendCommand={sendCommand}
              cmdMethod={cmdMethod}
              setCmdMethod={setCmdMethod}
              cmdPath={cmdPath}
              setCmdPath={setCmdPath}
              cmdBody={cmdBody}
              setCmdBody={setCmdBody}
              reload={loadPage}
            />
          )}
          {page === "computer" && !detail && <div className="dwm-empty">Загрузка данных компьютера…</div>}

          {page === "enroll" && (
            <>
              <div className="dwm-page-head">
                <h1>Подключение агентов</h1>
                <span className="dwm-sub">одноразовые коды регистрации DiskWarden</span>
              </div>
              {canOperate && (
                <div className="dwm-panel">
                  <div className="dwm-panel-head">Новый код подключения</div>
                  <div className="dwm-panel-body">
                    <form className="dwm-form" onSubmit={createEnroll}>
                      <div className="dwm-field">
                        <label>Группа</label>
                        <input value={enrollGroup} onChange={(e) => setEnrollGroup(e.target.value)} placeholder="Например, Офис" />
                      </div>
                      <div className="dwm-field">
                        <label>Заметка</label>
                        <input value={enrollNote} onChange={(e) => setEnrollNote(e.target.value)} placeholder="Кому или куда" />
                      </div>
                      <div className="dwm-field">
                        <label>Срок, часов</label>
                        <input type="number" min={1} max={2160} value={enrollTtl} onChange={(e) => setEnrollTtl(Number(e.target.value))} style={{ minWidth: 90, width: 90 }} />
                      </div>
                      <button className="dwm-btn" type="submit">Создать код</button>
                    </form>
                    <div className="dwm-sub" style={{ marginTop: 8 }}>
                      В DiskWarden укажите адрес DWM (этот сервер, порт 9440 по умолчанию); код используется один раз.
                    </div>
                  </div>
                </div>
              )}
              <div className="dwm-panel">
                <div className="dwm-panel-head">Коды</div>
                <table className="dwm-table">
                  <thead>
                    <tr>
                      <th>Код</th>
                      <th>Группа</th>
                      <th>Заметка</th>
                      <th>Создан</th>
                      <th>Действует до</th>
                      <th>Статус</th>
                    </tr>
                  </thead>
                  <tbody>
                    {tokens.map((t) => {
                      const used = !!t.usedAt;
                      const expired = !used && t.expiresAt < Date.now();
                      return (
                        <tr key={t.token}>
                          <td className="dwm-mono">
                            {t.token}{" "}
                            <button className="dwm-btn secondary sm" onClick={() => copy(t.token)}>Копировать</button>
                          </td>
                          <td>{t.group || "—"}</td>
                          <td>{t.note || "—"}</td>
                          <td>{fmtTime(t.createdAt)}</td>
                          <td>{fmtTime(t.expiresAt)}</td>
                          <td>
                            {used ? (
                              <span className="dwm-badge muted">использован</span>
                            ) : expired ? (
                              <span className="dwm-badge crit">истёк</span>
                            ) : (
                              <span className="dwm-badge ok">активен</span>
                            )}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
                {tokens.length === 0 && <div className="dwm-empty">Кодов подключения пока нет.</div>}
              </div>
            </>
          )}

          {page === "audit" && (
            <>
              <div className="dwm-page-head">
                <h1>Журнал</h1>
                <span className="dwm-sub">входы, коды подключения, команды и действия пользователей</span>
              </div>
              <div className="dwm-panel">
                <table className="dwm-table">
                  <thead>
                    <tr>
                      <th>Время</th>
                      <th>Пользователь</th>
                      <th>Действие</th>
                      <th>Объект</th>
                      <th>Подробности</th>
                    </tr>
                  </thead>
                  <tbody>
                    {audit.map((e) => (
                      <tr key={e.id}>
                        <td>{fmtTime(e.at)}</td>
                        <td>{e.username}</td>
                        <td><span className="dwm-badge muted">{e.action}</span></td>
                        <td className="dwm-mono">{e.target}</td>
                        <td className="dwm-mono">{e.details}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
                {audit.length === 0 && <div className="dwm-empty">Журнал пуст.</div>}
              </div>
            </>
          )}

          {page === "users" && user.role === "admin" && (
            <>
              <div className="dwm-page-head">
                <h1>Пользователи</h1>
                <span className="dwm-sub">администратор, оператор, наблюдатель</span>
              </div>
              <div className="dwm-panel">
                <div className="dwm-panel-head">Новый пользователь</div>
                <div className="dwm-panel-body">
                  <form className="dwm-form" onSubmit={createUser}>
                    <div className="dwm-field">
                      <label>Логин</label>
                      <input value={newUser.username} onChange={(e) => setNewUser({ ...newUser, username: e.target.value })} />
                    </div>
                    <div className="dwm-field">
                      <label>Пароль</label>
                      <input type="password" value={newUser.password} onChange={(e) => setNewUser({ ...newUser, password: e.target.value })} />
                    </div>
                    <div className="dwm-field">
                      <label>Роль</label>
                      <select value={newUser.role} onChange={(e) => setNewUser({ ...newUser, role: e.target.value })}>
                        <option value="viewer">viewer — просмотр</option>
                        <option value="operator">operator — команды и коды</option>
                        <option value="admin">admin — всё</option>
                      </select>
                    </div>
                    <button className="dwm-btn" type="submit">Создать</button>
                  </form>
                </div>
              </div>
              <div className="dwm-panel">
                <div className="dwm-panel-head">Учётные записи</div>
                <table className="dwm-table">
                  <thead>
                    <tr>
                      <th>Логин</th>
                      <th>Роль</th>
                      <th>Создан</th>
                    </tr>
                  </thead>
                  <tbody>
                    {users.map((u) => (
                      <tr key={u.id}>
                        <td>{u.username}</td>
                        <td><span className="dwm-badge muted">{u.role}</span></td>
                        <td>{fmtTime(u.createdAt)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </>
          )}
        </main>
      </div>
    </div>
  );
}

function OverviewPage({ overview, onOpenAgent, onAllAgents }: { overview: any; onOpenAgent: (id: string) => void; onAllAgents: () => void }) {
  if (!overview) return <div className="dwm-empty">Загрузка обзора…</div>;
  const used = overview.totalBytes > 0 ? ((overview.totalBytes - overview.freeBytes) / overview.totalBytes) * 100 : 0;
  return (
    <>
      <div className="dwm-page-head">
        <h1>Обзор</h1>
        <span className="dwm-sub">сводка по агентам и дискам</span>
      </div>
      <div className="dwm-grid">
        <div className={`dwm-card ${overview.agentsOnline === overview.agentsTotal && overview.agentsTotal > 0 ? "ok" : ""}`}>
          <div className="label">Агенты онлайн</div>
          <div className="value">{overview.agentsOnline} / {overview.agentsTotal}</div>
          <div className="hint">связь за последние 35 секунд</div>
        </div>
        <div className={`dwm-card ${overview.disksCritical > 0 ? "crit" : overview.disksWarning > 0 ? "warn" : "ok"}`}>
          <div className="label">Диски</div>
          <div className="value">{overview.disksGood} <span style={{ fontSize: 14, fontWeight: 500 }}>в норме</span></div>
          <div className="hint">внимание: {overview.disksWarning} · критично: {overview.disksCritical} · всего: {overview.disksTotal}</div>
        </div>
        <div className="dwm-card">
          <div className="label">Свободно в сети</div>
          <div className="value">{fmtBytes(overview.freeBytes)}</div>
          <div className="hint">из {fmtBytes(overview.totalBytes)} · занято {used.toFixed(1)}%</div>
        </div>
        <div className="dwm-card">
          <div className="label">Команды в работе</div>
          <div className="value">{overview.pendingCommands}</div>
          <div className="hint">в очереди и отправлены агентам</div>
        </div>
      </div>

      <div className="dwm-panel">
        <div className="dwm-panel-head">
          Требуют внимания
          <button className="dwm-btn secondary sm" onClick={onAllAgents}>Все компьютеры</button>
        </div>
        <table className="dwm-table">
          <thead>
            <tr>
              <th>Компьютер</th>
              <th>Диск</th>
              <th>Статус</th>
              <th>Причина</th>
            </tr>
          </thead>
          <tbody>
            {(overview.attention || []).map((a: any, i: number) => (
              <tr key={i} className="clickable" onClick={() => onOpenAgent(a.agentId)}>
                <td><b>{a.host || a.agentId}</b></td>
                <td>{a.disk || "—"}</td>
                <td><span className={`dwm-badge ${a.health === "critical" || a.health === "bad" ? "crit" : "warn"}`}>{a.health}</span></td>
                <td>{a.reason || "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {(overview.attention || []).length === 0 && <div className="dwm-empty">Проблемных дисков нет.</div>}
      </div>

      <div className="dwm-panel">
        <div className="dwm-panel-head">Последние события</div>
        <table className="dwm-table">
          <thead>
            <tr>
              <th>Время</th>
              <th>Пользователь</th>
              <th>Действие</th>
              <th>Объект</th>
              <th>Подробности</th>
            </tr>
          </thead>
          <tbody>
            {(overview.events || []).map((e: any) => (
              <tr key={e.at + e.action}>
                <td>{fmtTime(e.at)}</td>
                <td>{e.username}</td>
                <td>{e.action}</td>
                <td className="dwm-mono">{e.target}</td>
                <td className="dwm-mono">{e.details}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {(overview.events || []).length === 0 && <div className="dwm-empty">Событий пока нет.</div>}
      </div>
    </>
  );
}

function AgentPage({
  detail,
  canOperate,
  onBack,
  onSendCommand,
  cmdMethod,
  setCmdMethod,
  cmdPath,
  setCmdPath,
  cmdBody,
  setCmdBody,
  reload,
}: {
  detail: any;
  canOperate: boolean;
  onBack: () => void;
  onSendCommand: (e: React.FormEvent) => void;
  cmdMethod: string;
  setCmdMethod: (v: string) => void;
  cmdPath: string;
  setCmdPath: (v: string) => void;
  cmdBody: string;
  setCmdBody: (v: string) => void;
  reload: () => void;
}) {
  const a = detail.agent;
  const disks: any[] = detail.disks || [];
  const commands: any[] = detail.commands || [];
  return (
    <>
      <div className="dwm-page-head">
        <button className="dwm-btn secondary sm" onClick={onBack}>← Компьютеры</button>
        <h1>{a.host || "(без имени)"}</h1>
        <span className={`dwm-badge ${a.online ? "ok" : "muted"}`}>
          <span className={`dwm-dot ${a.online ? "on" : ""}`} />
          {a.online ? "онлайн" : "офлайн"}
        </span>
        <button className="dwm-btn secondary sm" onClick={reload}>Обновить</button>
      </div>

      <div className="dwm-grid">
        <div className="dwm-card">
          <div className="label">Диски</div>
          <div className="value">{a.disksGood} / {a.disksTotal}</div>
          <div className="hint">внимание: {a.disksWarning} · критично: {a.disksCritical}</div>
        </div>
        <div className="dwm-card">
          <div className="label">Занято</div>
          <div className="value">{a.totalBytes > 0 ? Math.round(((a.totalBytes - a.freeBytes) / a.totalBytes) * 100) : 0}%</div>
          <div className="hint">свободно {fmtBytes(a.freeBytes)} из {fmtBytes(a.totalBytes)}</div>
        </div>
        <div className="dwm-card">
          <div className="label">Агент</div>
          <div className="value" style={{ fontSize: 16 }}>v{a.version || "?"}</div>
          <div className="hint">{a.os || "ОС неизвестна"} · {a.ip || "IP неизвестен"}</div>
        </div>
        <div className="dwm-card">
          <div className="label">Последняя связь</div>
          <div className="value" style={{ fontSize: 16 }}>{fmtTime(a.lastSeen)}</div>
          <div className="hint">группа: {a.group || "—"}</div>
        </div>
      </div>

      <div className="dwm-panel">
        <div className="dwm-panel-head">Диски и SMART</div>
        <table className="dwm-table">
          <thead>
            <tr>
              <th>Диск</th>
              <th>Модель</th>
              <th>Статус</th>
              <th>Температура</th>
              <th>SMART</th>
              <th>Источник</th>
              <th>Свободно</th>
            </tr>
          </thead>
          <tbody>
            {disks.map((d, i) => (
              <tr key={d.id || i}>
                <td><b>{d.code || d.name || `Диск ${i + 1}`}</b><div className="dwm-sub">{d.target || ""}</div></td>
                <td>{d.model || "—"}</td>
                <td>
                  <span className={`dwm-badge ${d.health === "critical" || d.health === "bad" ? "crit" : d.health === "warning" || d.health === "warn" ? "warn" : d.health === "good" ? "ok" : "muted"}`}>
                    {d.health || "unknown"}
                  </span>
                </td>
                <td>{d.temperatureC != null ? `${d.temperatureC} °C` : "—"}</td>
                <td>
                  {d.virtualDisk ? (
                    <span className="dwm-badge muted">виртуальный диск</span>
                  ) : d.smartSupported ? (
                    <span className="dwm-badge ok">доступен</span>
                  ) : (
                    <span className="dwm-badge warn">{d.smartUnavailableReason || "недоступен"}</span>
                  )}
                </td>
                <td className="dwm-mono">{d.smartSource || "—"}</td>
                <td>{fmtBytes(d.freeBytes)}{d.totalBytes ? ` / ${fmtBytes(d.totalBytes)}` : ""}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {disks.length === 0 && (
          <div className="dwm-empty">
            Агент ещё не прислал телеметрию. Проверьте адрес DWM в DiskWarden → Настройки → Сервер DWM.
          </div>
        )}
      </div>

      <div className="dwm-panel">
        <div className="dwm-panel-head">Команды</div>
        {canOperate ? (
          <div className="dwm-panel-body">
            <form className="dwm-form" onSubmit={onSendCommand}>
              <div className="dwm-field">
                <label>Метод</label>
                <select value={cmdMethod} onChange={(e) => setCmdMethod(e.target.value)} style={{ minWidth: 95 }}>
                  {["GET", "POST", "PUT", "PATCH", "DELETE"].map((m) => <option key={m}>{m}</option>)}
                </select>
              </div>
              <div className="dwm-field">
                <label>Путь локального API агента</label>
                <input value={cmdPath} onChange={(e) => setCmdPath(e.target.value)} style={{ minWidth: 260 }} />
              </div>
              <div className="dwm-field">
                <label>Тело (JSON)</label>
                <textarea rows={2} value={cmdBody} onChange={(e) => setCmdBody(e.target.value)} />
              </div>
              <button className="dwm-btn" type="submit">Отправить</button>
            </form>
            <div className="dwm-sub" style={{ marginTop: 6 }}>
              Разрешены только пути /api/*. Команда попадёт в журнал аудита и выполнится службой DiskWarden на ПК.
            </div>
          </div>
        ) : (
          <div className="dwm-empty">Роль «наблюдатель» не может отправлять команды.</div>
        )}
        <table className="dwm-table">
          <thead>
            <tr>
              <th>#</th>
              <th>Команда</th>
              <th>Статус</th>
              <th>Результат</th>
              <th>Автор</th>
              <th>Создана</th>
              <th>Завершена</th>
            </tr>
          </thead>
          <tbody>
            {commands.map((c) => (
              <tr key={c.id}>
                <td>{c.id}</td>
                <td className="dwm-mono">{c.method} {c.path}</td>
                <td><span className={`dwm-badge ${c.status === "done" ? "ok" : c.status === "sent" ? "warn" : "muted"}`}>{c.status}</span></td>
                <td className="dwm-mono">{c.resultStatus != null ? `HTTP ${c.resultStatus}` : "—"}</td>
                <td>{c.createdBy}</td>
                <td>{fmtTime(c.createdAt)}</td>
                <td>{fmtTime(c.doneAt)}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {commands.length === 0 && <div className="dwm-empty">Команд пока не было.</div>}
      </div>

      <div className="dwm-panel">
        <div className="dwm-panel-head">Телеметрия (сырые данные)</div>
        <div className="dwm-panel-body">
          <pre className="dwm-mono" style={{ margin: 0, maxHeight: 320, overflow: "auto", whiteSpace: "pre-wrap" }}>
            {JSON.stringify(detail.telemetry || {}, null, 2)}
          </pre>
        </div>
      </div>
    </>
  );
}
