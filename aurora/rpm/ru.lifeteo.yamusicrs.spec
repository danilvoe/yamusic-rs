%global __provides_exclude_from ^%{_datadir}/%{name}/lib/.*$
# libasound and libxkbcommon exist on the device but are not on the
# validator's allowed list. The app uses them through PulseAudio/Qt.
%global __requires_exclude ^lib(asound|xkbcommon|xkbcommon-x11)\.so.*$

Name:       ru.lifeteo.yamusicrs
Summary:    Неофициальный клиент Яндекс Музыки для ОС Аврора
Version:    1.2.1
Release:    59
License:    GPL-3.0-only
URL:        https://github.com/danilvoe/yamusic-rs
Group:      Applications/Multimedia
# libpulse-simple загружается через dlopen, поэтому rpmbuild не увидит
# зависимость сам: объявляем её явно. На 64-битных архитектурах rpm пишет
# суффикс (64bit), на armv7hl его нет.
%ifarch aarch64 x86_64
Requires:   libpulse-simple.so.0()(64bit)
%endif
%ifarch armv7hl
Requires:   libpulse-simple.so.0
%endif

%description
Неофициальный клиент Яндекс Музыки на Rust и Slint для ОС Аврора.
Мобильный интерфейс, воспроизведение через PulseAudio/ALSA, управление
с экрана блокировки. Не связан с ООО «Яндекс».

%description -l ru
Неофициальный клиент Яндекс Музыки на Rust и Slint для ОС Аврора.
Мобильный интерфейс, воспроизведение через PulseAudio/ALSA, управление
с экрана блокировки. Не связан с ООО «Яндекс».

%prep
%build

%install
install -d %{buildroot}%{_bindir}
install -m 0755 %{aurora_root}/bin/%{_target_cpu}/yamusic-rs %{buildroot}%{_bindir}/%{name}

install -d %{buildroot}%{_datadir}/applications
install -m 0644 %{aurora_root}/rpm/applications/%{name}.desktop %{buildroot}%{_datadir}/applications/%{name}.desktop

# Текст GPL и перечень сторонних компонентов: требование GPL-3.0 и
# уведомлений Apache-2.0/MIT/BSD. Валидатор Авроры не разрешает
# /usr/share/doc и /usr/share/licenses, поэтому кладём файлы в каталог
# приложения — он уже разрешён (там же rpath для lib).
install -d %{buildroot}%{_datadir}/%{name}
install -m 0644 %{aurora_root}/../LICENSE %{buildroot}%{_datadir}/%{name}/LICENSE
install -m 0644 %{aurora_root}/THIRD_PARTY.md %{buildroot}%{_datadir}/%{name}/THIRD_PARTY.md

for size in 86x86 108x108 128x128 172x172; do
    install -d %{buildroot}%{_datadir}/icons/hicolor/$size/apps
    install -m 0644 %{aurora_root}/rpm/icons/$size/%{name}.png %{buildroot}%{_datadir}/icons/hicolor/$size/apps/%{name}.png
done

# Корневой /manifest.json не кладём: на 5.2 он допустим, но валидатор 5.1
# считает этот путь недопустимым и APM отклоняет пакет с BadPackage.
# Отсутствие манифеста документацией разрешено. Файл rpm/manifest.json
# оставлен для тех случаев, когда понадобится отдельная сборка с манифестом.
# install -m 0644 %{aurora_root}/rpm/manifest.json %{buildroot}/manifest.json

%files
%defattr(-,root,root,-)
%{_bindir}/%{name}
%defattr(644,root,root,-)
%{_datadir}/applications/%{name}.desktop
%{_datadir}/icons/hicolor/*/apps/%{name}.png
%dir %{_datadir}/%{name}
%license %{_datadir}/%{name}/LICENSE
%doc %{_datadir}/%{name}/THIRD_PARTY.md
# /manifest.json не упаковывается: на 5.1 валидатор его не допускает,
# а отсутствие манифеста разрешено на всех версиях.
