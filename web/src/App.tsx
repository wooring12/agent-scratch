import { useEffect, useState } from "react";
import { DocumentsPage } from "./pages/DocumentsPage";
import { RunsPage } from "./pages/RunsPage";
import { SearchPage } from "./pages/SearchPage";
import { SettingsPage } from "./pages/SettingsPage";

const TABS = [
  { key: "runs", label: "실행" },
  { key: "documents", label: "문서" },
  { key: "search", label: "검색 시험" },
  { key: "settings", label: "설정" },
] as const;

type TabKey = (typeof TABS)[number]["key"];

function tabFromHash(): TabKey {
  const key = window.location.hash.replace("#", "");
  return TABS.some((t) => t.key === key) ? (key as TabKey) : "runs";
}

export function App() {
  const [tab, setTab] = useState<TabKey>(tabFromHash);

  useEffect(() => {
    const onHash = () => setTab(tabFromHash());
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);

  return (
    <div className="app">
      <header className="topbar">
        <span className="brand">Agent Scratch</span>
        <nav>
          {TABS.map((t) => (
            <a key={t.key} href={`#${t.key}`} className={t.key === tab ? "tab active" : "tab"}>
              {t.label}
            </a>
          ))}
        </nav>
      </header>
      <main className="page">
        {tab === "runs" && <RunsPage />}
        {tab === "documents" && <DocumentsPage />}
        {tab === "search" && <SearchPage />}
        {tab === "settings" && <SettingsPage />}
      </main>
    </div>
  );
}
