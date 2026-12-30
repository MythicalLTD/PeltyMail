import { useNavigate, useParams } from 'react-router';
import { Menu } from '@mantine/core';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { IconHistory, IconMessagePlus, IconSettings, IconTrash } from '@tabler/icons-react';
import { api } from '../lib/api';
import type { ChatInfo } from '../lib/ai';
import { Chat } from '../components/ai/Chat';
import { OfflineBanner, Sidebar, TabBar, useIsDesktop } from '../components/Shell';
import { Circle } from '../components/ui';

export default function AssistantPage() {
  const desktop = useIsDesktop();
  const navigate = useNavigate();
  const qc = useQueryClient();
  const id = Number(useParams().id) || null;
  const { data: chats = [] } = useQuery({ queryKey: ['ai-chats'], queryFn: () => api.get<ChatInfo[]>('/ai/chats') });
  const open = (to: number | null) => navigate(to ? `/assistant/${to}` : '/assistant');
  const remove = async (c: number) => {
    await api.del(`/ai/chats/${c}`);
    if (c === id) open(null);
    void qc.invalidateQueries({ queryKey: ['ai-chats'] });
  };
  const chat = <Chat chatId={id} onChat={(c) => c !== id && navigate(`/assistant/${c}`, { replace: true })} />;

  if (!desktop) {
    return (
      <>
        <main className="pm-ai-phone">
          <OfflineBanner />
          <div className="pm-ai-phone-head">
            <Menu position="bottom-start" width={280}>
              <Menu.Target>
                <span><Circle label="Earlier chats" size={38}><IconHistory size={19} stroke={1.7} /></Circle></span>
              </Menu.Target>
              <Menu.Dropdown mah={400} style={{ overflowY: 'auto' }}>
                {!chats.length && <Menu.Label>No chats yet</Menu.Label>}
                {chats.map((c) => <Menu.Item key={c.id} onClick={() => open(c.id)}>{c.title}</Menu.Item>)}
                {id && <><Menu.Divider /><Menu.Item color="red" leftSection={<IconTrash size={16} />} onClick={() => void remove(id)}>Delete this chat</Menu.Item></>}
              </Menu.Dropdown>
            </Menu>
            Assistant
            <Circle label="New chat" size={38} onClick={() => open(null)}><IconMessagePlus size={19} stroke={1.7} /></Circle>
          </div>
          {chat}
        </main>
        <TabBar />
      </>
    );
  }
  return (
    <div className="pm-desktop-shell">
      <Sidebar />
      <main className="pm-mail-main" style={{ flex: 1, minWidth: 0 }}>
        <div className="pm-ai-page">
          <nav className="pm-ai-list pm-scroll" aria-label="Chats">
            <button type="button" className="pm-navitem" data-active={id === null} onClick={() => open(null)}><IconMessagePlus size={17} stroke={1.6} /> New chat</button>
            <button type="button" className="pm-navitem" onClick={() => navigate('/settings/ai')}><IconSettings size={17} stroke={1.6} /> Settings</button>
            {chats.length > 0 && <div className="pm-sidebar-section">Chats</div>}
            {chats.map((c) => (
              <div key={c.id} className="pm-ai-row">
                <button type="button" className="pm-navitem" data-active={c.id === id} onClick={() => open(c.id)}><span className="pm-ai-list-title">{c.title}</span></button>
                <button type="button" aria-label={`Delete ${c.title}`} title="Delete" onClick={() => void remove(c.id)}><IconTrash size={14} stroke={1.7} /></button>
              </div>
            ))}
          </nav>
          <div className="pm-ai-main"><OfflineBanner />{chat}</div>
        </div>
      </main>
    </div>
  );
}
