try {
  const theme = localStorage.getItem('kirzner-theme')
  if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme
} catch {}
