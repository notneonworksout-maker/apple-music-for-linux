import St from 'gi://St';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import { Slider } from 'resource:///org/gnome/shell/ui/slider.js';
import { Extension } from 'resource:///org/gnome/shell/extensions/extension.js';

const BUS_NAME = 'org.mpris.MediaPlayer2.apple_music_linux';
const OBJ_PATH = '/org/mpris/MediaPlayer2';
const ROOT_IFACE = 'org.mpris.MediaPlayer2';
const PLAYER_IFACE = 'org.mpris.MediaPlayer2.Player';
const DAEMON_IFACE = 'org.applemusic.Linux.Daemon';
const PROPS_IFACE = 'org.freedesktop.DBus.Properties';

function fmtTime(sec) {
    const s = Math.max(0, Math.floor(sec || 0));
    const m = Math.floor(s / 60);
    const r = s % 60;
    return `${m}:${r < 10 ? '0' : ''}${r}`;
}

export default class AppleMusicTopBarExtension extends Extension {
    enable() {
        this._isPlaying = false;
        this._lastArtUrl = '';
        this._fullMarquee = 'Apple Music';
        this._marqueeOffset = 0;
        this._trackId = '/org/applemusic/track/0';
        this._durationSecs = 0;
        this._positionSecs = 0;
        this._accent = '#fa233b';
        this._scrubbing = false;
        this._eqStep = 0;

        this._indicator = new PanelMenu.Button(0.5, 'Apple Music', false);

        // --- Expressive Top-Bar Pill: Mini Art + Animated EQ Bars + Scrolling Track Label ---
        const pillBox = new St.BoxLayout({ style_class: 'panel-status-menu-box amfl-pill-box' });

        this._miniArt = new St.Bin({
            style_class: 'amfl-mini-art',
            y_align: Clutter.ActorAlign.CENTER,
        });
        this._miniFallback = new St.Icon({
            icon_name: 'audio-x-generic-symbolic',
            icon_size: 13,
            style: 'color: white;',
        });
        this._miniArt.set_child(this._miniFallback);

        this._eqBox = new St.BoxLayout({
            style_class: 'amfl-eq-box',
            y_align: Clutter.ActorAlign.CENTER,
        });
        this._eqBars = [0, 1, 2].map(() => {
            const bar = new St.Widget({
                style_class: 'amfl-eq-bar',
                y_align: Clutter.ActorAlign.END,
                style: 'height: 4px;',
            });
            this._eqBox.add_child(bar);
            return bar;
        });
        this._eqBox.hide();

        this._label = new St.Label({
            text: 'Apple Music',
            y_align: Clutter.ActorAlign.CENTER,
        });

        pillBox.add_child(this._miniArt);
        pillBox.add_child(this._eqBox);
        pillBox.add_child(this._label);
        this._indicator.add_child(pillBox);

        // --- Native iOS-Style Now Playing Card inside GNOME Shell Popover (ZERO gray menu) ---
        const cardItem = new PopupMenu.PopupBaseMenuItem({ reactive: false, can_focus: false });
        this._cardCol = new St.BoxLayout({
            vertical: true,
            style_class: 'amfl-popover-card',
            x_expand: true,
        });

        // Large centered rounded album cover
        const artWrap = new St.Bin({ x_align: Clutter.ActorAlign.CENTER });
        this._bigArt = new St.Bin({ style_class: 'amfl-big-art' });
        this._bigFallback = new St.Icon({
            icon_name: 'audio-x-generic-symbolic',
            icon_size: 56,
            style: 'color: white;',
        });
        this._bigArt.set_child(this._bigFallback);
        artWrap.set_child(this._bigArt);

        // Track Title & Artist
        const metaBox = new St.BoxLayout({ vertical: true, style: 'spacing: 2px; padding-top: 4px;' });
        this._titleLbl = new St.Label({ text: 'Apple Music', style_class: 'amfl-title' });
        this._artistLbl = new St.Label({ text: 'Ready to play', style_class: 'amfl-artist' });
        metaBox.add_child(this._titleLbl);
        metaBox.add_child(this._artistLbl);

        // Interactive Scrub Bar + Timestamps
        this._scrubSlider = new Slider(0);
        this._scrubSlider.connect('drag-begin', () => { this._scrubbing = true; });
        this._scrubSlider.connect('drag-end', () => {
            this._scrubbing = false;
            if (this._durationSecs > 0) {
                const targetUs = Math.floor(this._scrubSlider.value * this._durationSecs * 1000000);
                this._callWithArgs(
                    PLAYER_IFACE,
                    'SetPosition',
                    new GLib.Variant('(ox)', [this._trackId, targetUs])
                );
            }
        });

        const timeRow = new St.BoxLayout({ x_expand: true });
        this._curTimeLbl = new St.Label({ text: '0:00', style_class: 'amfl-time-label', x_expand: true });
        this._remTimeLbl = new St.Label({ text: '-0:00', style_class: 'amfl-time-label' });
        timeRow.add_child(this._curTimeLbl);
        timeRow.add_child(this._remTimeLbl);

        // Media Playback Controls (Prev / Play-Pause / Next)
        const ctrlRow = new St.BoxLayout({
            x_align: Clutter.ActorAlign.CENTER,
            style: 'spacing: 14px; padding: 4px 0;',
        });
        const makeIconBtn = (iconName, cls, cb) => {
            const b = new St.Button({
                style_class: cls,
                child: new St.Icon({ icon_name: iconName, icon_size: 18 }),
            });
            b.connect('clicked', cb);
            return b;
        };

        const prevBtn = makeIconBtn('media-skip-backward-symbolic', 'amfl-ctrl-btn', () =>
            this._call(PLAYER_IFACE, 'Previous')
        );
        this._playIcon = new St.Icon({ icon_name: 'media-playback-start-symbolic', icon_size: 20 });
        this._playBtn = new St.Button({ style_class: 'amfl-ctrl-primary', child: this._playIcon });
        this._playBtn.connect('clicked', () => this._call(PLAYER_IFACE, 'PlayPause'));
        const nextBtn = makeIconBtn('media-skip-forward-symbolic', 'amfl-ctrl-btn', () =>
            this._call(PLAYER_IFACE, 'Next')
        );
        ctrlRow.add_child(prevBtn);
        ctrlRow.add_child(this._playBtn);
        ctrlRow.add_child(nextBtn);

        // Live Volume Slider
        const volRow = new St.BoxLayout({ style: 'spacing: 8px;', y_align: Clutter.ActorAlign.CENTER });
        volRow.add_child(new St.Icon({ icon_name: 'audio-volume-high-symbolic', icon_size: 14 }));
        this._volSlider = new Slider(1.0);
        this._volSlider.connect('notify::value', () => {
            if (this._volSlider._dragging) {
                this._setProp(PLAYER_IFACE, 'Volume', new GLib.Variant('d', this._volSlider.value));
            }
        });
        this._volSlider.connect('drag-end', () => {
            this._setProp(PLAYER_IFACE, 'Volume', new GLib.Variant('d', this._volSlider.value));
        });
        volRow.add_child(this._volSlider);

        // Compact Action Pills (Open App | Mini | EQ | Quit)
        const pillRow = new St.BoxLayout({
            x_align: Clutter.ActorAlign.CENTER,
            style: 'spacing: 6px; padding-top: 6px;',
        });
        const makePill = (label, cb) => {
            const b = new St.Button({ style_class: 'amfl-action-pill', label });
            b.connect('clicked', cb);
            return b;
        };
        const openBtn = makePill('Open App', () => {
            this._indicator.menu.close();
            this._call(ROOT_IFACE, 'Raise');
        });
        const miniBtn = makePill('Mini', () => {
            this._indicator.menu.close();
            this._call(DAEMON_IFACE, 'OpenMini');
        });
        this._eqBtn = makePill('EQ: Flat', () => {
            this._call(DAEMON_IFACE, 'CycleEqPreset');
            GLib.timeout_add(GLib.PRIORITY_DEFAULT, 180, () => {
                this._refreshDaemonProps();
                return GLib.SOURCE_REMOVE;
            });
        });
        const quitBtn = makePill('Quit', () => {
            this._indicator.menu.close();
            this._call(ROOT_IFACE, 'Quit');
        });
        pillRow.add_child(openBtn);
        pillRow.add_child(miniBtn);
        pillRow.add_child(this._eqBtn);
        pillRow.add_child(quitBtn);

        this._cardCol.add_child(artWrap);
        this._cardCol.add_child(metaBox);
        this._cardCol.add_child(this._scrubSlider);
        this._cardCol.add_child(timeRow);
        this._cardCol.add_child(ctrlRow);
        this._cardCol.add_child(volRow);
        this._cardCol.add_child(pillRow);
        cardItem.add_child(this._cardCol);
        this._indicator.menu.addMenuItem(cardItem);

        Main.panel.addToStatusArea(this.uuid, this._indicator);

        // Live state poll (1s) + equalizer/marquee tick (280ms)
        this._pollId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 1, () => {
            this._refreshAll();
            return GLib.SOURCE_CONTINUE;
        });
        this._animId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 280, () => {
            this._tickAnimations();
            return GLib.SOURCE_CONTINUE;
        });
        this._refreshAll();
    }

    _tickAnimations() {
        if (this._isPlaying) {
            this._eqBox.show();
            this._eqStep = (this._eqStep + 1) % 6;
            const heights = [
                [4, 11, 7],
                [9, 6, 13],
                [12, 13, 5],
                [6, 8, 12],
                [11, 4, 9],
                [7, 12, 6],
            ][this._eqStep];
            for (let i = 0; i < 3; i++) {
                this._eqBars[i].set_style(
                    `height: ${heights[i]}px; background-color: ${this._accent};`
                );
            }
        } else {
            this._eqBox.hide();
        }

        // Smooth marquee scroll when track text exceeds 26 chars
        const full = this._fullMarquee;
        if (full.length > 26 && this._isPlaying) {
            const padded = `${full}   •   `;
            this._marqueeOffset = (this._marqueeOffset + 1) % padded.length;
            const doubled = padded + padded;
            this._label.set_text(doubled.slice(this._marqueeOffset, this._marqueeOffset + 26));
        } else {
            this._label.set_text(full.length > 28 ? `${full.slice(0, 27)}…` : full);
        }
    }

    _applyAccent(hex) {
        if (!hex || hex === this._accent) return;
        this._accent = hex;
        this._playBtn.set_style(`background-color: ${hex}; color: #ffffff;`);
    }

    _refreshAll() {
        this._refreshMetadata();
        this._refreshPlaybackProps();
        this._refreshDaemonProps();
    }

    _refreshMetadata() {
        this._getProp(PLAYER_IFACE, 'Metadata', (val) => {
            const meta = val.deep_unpack();
            const title = meta['xesam:title'] ? meta['xesam:title'].deep_unpack() : '';
            const album = meta['xesam:album'] ? meta['xesam:album'].deep_unpack() : '';
            const artists = meta['xesam:artist'] ? meta['xesam:artist'].deep_unpack() : [];
            const artist = Array.isArray(artists) && artists.length > 0 ? artists[0] : '';
            const artUrl = meta['mpris:artUrl'] ? meta['mpris:artUrl'].deep_unpack() : '';
            const lenUs = meta['mpris:length'] ? meta['mpris:length'].deep_unpack() : 0;
            if (meta['mpris:trackid']) {
                this._trackId = meta['mpris:trackid'].deep_unpack();
            }
            this._durationSecs = lenUs > 0 ? lenUs / 1000000 : 0;

            if (title) {
                this._fullMarquee = artist ? `${title} — ${artist}` : title;
                this._titleLbl.set_text(title);
                this._artistLbl.set_text(album ? `${artist} • ${album}` : artist);
            } else {
                this._fullMarquee = 'Apple Music';
                this._titleLbl.set_text('Apple Music');
                this._artistLbl.set_text('Not Playing');
            }

            if (artUrl && artUrl !== this._lastArtUrl && artUrl.startsWith('https://')) {
                this._lastArtUrl = artUrl;
                const thumbUrl = artUrl.replace(/600x600|300x300/g, '64x64');
                this._miniArt.set_child(null);
                this._miniArt.set_style(
                    `background-image: url("${thumbUrl}"); background-size: cover; background-position: center;`
                );
                this._bigArt.set_child(null);
                this._bigArt.set_style(
                    `background-image: url("${artUrl}"); background-size: cover; background-position: center;`
                );
            } else if (!artUrl && this._lastArtUrl !== '') {
                this._lastArtUrl = '';
                this._miniArt.set_style('');
                this._miniArt.set_child(this._miniFallback);
                this._bigArt.set_style('');
                this._bigArt.set_child(this._bigFallback);
            }
        });
    }

    _refreshPlaybackProps() {
        this._getProp(PLAYER_IFACE, 'PlaybackStatus', (val) => {
            const st = val.deep_unpack();
            this._isPlaying = st === 'Playing';
            this._playIcon.set_icon_name(
                this._isPlaying ? 'media-playback-pause-symbolic' : 'media-playback-start-symbolic'
            );
        });

        this._getProp(PLAYER_IFACE, 'Position', (val) => {
            const posUs = val.deep_unpack();
            this._positionSecs = posUs > 0 ? posUs / 1000000 : 0;
            this._curTimeLbl.set_text(fmtTime(this._positionSecs));
            this._remTimeLbl.set_text(`-${fmtTime(Math.max(0, this._durationSecs - this._positionSecs))}`);
            if (!this._scrubbing && this._durationSecs > 0) {
                this._scrubSlider.value = Math.min(1, this._positionSecs / this._durationSecs);
            }
        });

        this._getProp(PLAYER_IFACE, 'Volume', (val) => {
            if (!this._volSlider._dragging) {
                this._volSlider.value = Math.max(0, Math.min(1, val.deep_unpack()));
            }
        });
    }

    _refreshDaemonProps() {
        this._getProp(DAEMON_IFACE, 'ActiveEqPreset', (val) => {
            const preset = val.deep_unpack();
            const shortName = preset.replace(/^AutoEQ:\s*/i, '');
            this._eqBtn.set_label(`EQ: ${shortName.length > 10 ? shortName.slice(0, 9) + '…' : shortName}`);
        });
        this._getProp(DAEMON_IFACE, 'AccentColor', (val) => {
            this._applyAccent(val.deep_unpack());
        });
    }

    _getProp(iface, prop, cb) {
        Gio.DBus.session.call(
            BUS_NAME,
            OBJ_PATH,
            PROPS_IFACE,
            'Get',
            new GLib.Variant('(ss)', [iface, prop]),
            null,
            Gio.DBusCallFlags.NONE,
            1000,
            null,
            (conn, res) => {
                try {
                    const reply = conn.call_finish(res);
                    cb(reply.deep_unpack()[0]);
                } catch (_) {}
            }
        );
    }

    _setProp(iface, prop, variantVal) {
        Gio.DBus.session.call(
            BUS_NAME,
            OBJ_PATH,
            PROPS_IFACE,
            'Set',
            new GLib.Variant('(ssv)', [iface, prop, variantVal]),
            null,
            Gio.DBusCallFlags.NONE,
            1000,
            null,
            null
        );
    }

    _call(iface, method) {
        this._callWithArgs(iface, method, null);
    }

    _callWithArgs(iface, method, args) {
        Gio.DBus.session.call(
            BUS_NAME,
            OBJ_PATH,
            iface,
            method,
            args,
            null,
            Gio.DBusCallFlags.NONE,
            -1,
            null,
            null
        );
    }

    disable() {
        if (this._pollId) {
            GLib.source_remove(this._pollId);
            this._pollId = null;
        }
        if (this._animId) {
            GLib.source_remove(this._animId);
            this._animId = null;
        }
        if (this._indicator) {
            this._indicator.destroy();
            this._indicator = null;
        }
    }
}
