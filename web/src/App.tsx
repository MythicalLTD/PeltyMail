import { lazy, Suspense } from 'react';
import { Navigate, Route, Routes, useLocation } from 'react-router';
import {
  useAccounts,
  useAutoOfflinePrefetch,
  useDesktopApp,
  useLiveEvents,
  useMe,
  useSeedFromCache,
  useServiceWorkerNavigation,
  useStatus,
} from './hooks/data';
import { ComposeProvider } from './components/Compose';
import { CommandPalette } from './components/CommandPalette';
import { KeyboardShortcuts } from './components/KeyboardShortcuts';
import { allowNativeContextMenu } from './components/ContextMenu';
import { OAuthResult } from './components/OAuth';
import { OutboxPage, SnoozedPage } from './pages/Queues';
import { InviteAcceptPage, LoginPage, SetupPage, TwoFaRequiredGate, VerifyEmailPage, VerifyGate } from './pages/AuthPages';
import { MailLayout } from './pages/MailLayout';
import { AddressesPage, SettingsPage } from './pages/Settings';
import { AdminPage } from './pages/Admin';
import { Onboarding } from './pages/Onboarding';
import { CalendarPage } from './pages/Calendar';
import { ContactsPage } from './pages/Contacts';
import { MemosPage, TasksPage } from './pages/Tasks';
import { FullLoader } from './pages/Reader';
import { Backdrop } from './components/Backdrop';
import { TitleBar } from './components/Shell';
import { PrefsSync } from './components/PrefsSync';
import { useBrand } from './lib/brand';
import { appServer, isDesktopApp } from './lib/desktop';
import { UpdateNotice } from './components/AppUpdate';
import { ServerProblem } from './components/ServerConnect';
import { ConnectAppPage } from './pages/ConnectApp';
import { EmptyState } from './components/ui';
import { IconMail } from '@tabler/icons-react';

// with the editor and the diagrams, only for those who open them
const NewslettersPage = lazy(() => import('./pages/Newsletters'));
const AssistantPage = lazy(() => import('./pages/Assistant'));
const NotesPage = lazy(() => import('./pages/Notes'));
const PublicNotePage = lazy(() => import('./pages/PublicNote'));

function Home() {
  const { data: accounts, isLoading } = useAccounts();
  if (isLoading && !accounts) return <FullLoader />;
  if (!accounts) return <FullLoader />;
  if (accounts.length === 0) return <Navigate to="/welcome" replace />;
  const params = new URLSearchParams(window.location.search);
  const qs = new URLSearchParams();
  if (params.get('compose')) qs.set('compose', '1');
  if (params.get('mailto')) qs.set('mailto', params.get('mailto')!);
  if (params.get('share')) qs.set('share', '1');
  const q = qs.toString();
  return <Navigate to={`/mail/${accounts[0].id}/INBOX${q ? `?${q}` : ''}`} replace />;
}

function Authed() {
  const { data: me } = useMe();
  const mailOk = !!me && me.email_verified !== false && !me.requires_2fa_setup;
  useLiveEvents(mailOk);
  useAutoOfflinePrefetch(mailOk);
  useServiceWorkerNavigation();
  useDesktopApp(mailOk);
  return (
    <VerifyGate>
      <TwoFaRequiredGate>
        <ComposeProvider>
          <PrefsSync />
          <UpdateNotice />
          <OAuthResult />
          <CommandPalette />
          <KeyboardShortcuts />
          <Routes>
            <Route path="/" element={<Home />} />
            <Route path="/connect-app" element={<ConnectAppPage />} />
            <Route path="/welcome" element={<Onboarding />} />
            <Route path="/mail/:accountId/:folder" element={<MailLayout />} />
            <Route path="/mail/:accountId/:folder/:uid" element={<MailLayout />} />
            <Route path="/calendar" element={<CalendarPage />} />
            <Route path="/contacts" element={<ContactsPage />} />
            <Route path="/tasks" element={<TasksPage />} />
            <Route path="/memos" element={<MemosPage />} />
            <Route path="/assistant" element={<Suspense fallback={<FullLoader />}><AssistantPage /></Suspense>} />
            <Route path="/assistant/:id" element={<Suspense fallback={<FullLoader />}><AssistantPage /></Suspense>} />
            <Route path="/notes" element={<Suspense fallback={<FullLoader />}><NotesPage /></Suspense>} />
            <Route path="/notes/:key" element={<Suspense fallback={<FullLoader />}><NotesPage /></Suspense>} />
            <Route path="/addresses" element={<AddressesPage />} />
            <Route path="/outbox" element={<OutboxPage />} />
            <Route path="/newsletters" element={<Suspense fallback={<FullLoader />}><NewslettersPage /></Suspense>} />
            <Route path="/snoozed" element={<SnoozedPage />} />
            <Route path="/settings" element={<SettingsPage />} />
            <Route path="/settings/:tab" element={<SettingsPage />} />
            <Route path="/admin" element={<AdminPage />} />
            <Route path="/admin/:section" element={<AdminPage />} />
            <Route path="/admin/:section/:id" element={<AdminPage />} />
            <Route path="*" element={<Navigate to="/" replace />} />
          </Routes>
        </ComposeProvider>
      </TwoFaRequiredGate>
    </VerifyGate>
  );
}

function PublicAuthRoutes() {
  return (
    <Routes>
      <Route path="/invite/:token" element={<InviteAcceptPage />} />
      <Route path="/verify/:token" element={<VerifyEmailPage />} />
      <Route path="*" element={<LoginPage />} />
    </Routes>
  );
}

function Screens() {
  useSeedFromCache();
  const status = useStatus();
  const me = useMe();
  const { pathname } = useLocation();
  // keep showing the last known session while offline instead of bouncing to login
  if ((status.isLoading && !status.data) || (me.isLoading && me.data === undefined)) return <FullLoader />;
  if (status.data?.needs_setup) return <SetupPage />;
  // invite / verify links work signed-out
  if (!me.data && appServer) return <ServerProblem signedOut={me.data === null} />;
  if (!me.data && isDesktopApp)
    // only possible when the window outlived its session
    return <EmptyState icon={<IconMail size={26} stroke={1.5} />} title="Please restart PeltyMail" text="Quit the app and open it again." />;
  if (!me.data) {
    if (pathname.startsWith('/invite/') || pathname.startsWith('/verify/')) return <PublicAuthRoutes />;
    return <LoginPage />;
  }
  return <Authed />;
}

export function App() {
  useBrand();
  const { pathname } = useLocation();
  // the same page for everyone, signed in or not
  if (pathname.startsWith('/p/')) return <Suspense fallback={<FullLoader />}><PublicNotePage token={pathname.split('/')[2] ?? ''} /></Suspense>;
  return (
    <>
      <Backdrop />
      <TitleBar />
      <div
        className="pm-app"
        onContextMenu={(e) => {
          if (!allowNativeContextMenu(e.target)) e.preventDefault();
        }}
      >
        <Screens />
      </div>
    </>
  );
}
