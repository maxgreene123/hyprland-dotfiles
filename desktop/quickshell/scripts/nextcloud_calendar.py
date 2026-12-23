#!/usr/bin/env python3
"""Print Nextcloud calendar events as JSON for the dashboard."""
import base64
from concurrent.futures import ThreadPoolExecutor
import configparser
from datetime import datetime, time, timedelta
from http.client import HTTPException
import json
import os
from pathlib import Path
import subprocess
from urllib.error import HTTPError
from urllib.parse import urljoin
from urllib.request import Request, urlopen
from xml.etree import ElementTree

from icalendar import Calendar
import recurring_ical_events

SERVICE = 'quickshell-nextcloud-calendar'
# Seconds to answer the keyring's unlock prompt; the dashboard waits on this helper meanwhile.
KEYRING_TIMEOUT = 60
LOCKED = 'The keyring is locked. Unlock it to show events.'
LIMIT = 5
DAV = '{DAV:}'
CALDAV = '{urn:ietf:params:xml:ns:caldav}'
APPLE = '{http://apple.com/ns/ical/}'
SOURCE = '{http://calendarserver.org/ns/}source'
PROPFIND = b'''<d:propfind xmlns:d="DAV:" xmlns:a="http://apple.com/ns/ical/" xmlns:s="http://calendarserver.org/ns/">
<d:prop><d:resourcetype/><a:calendar-color/><s:source/></d:prop></d:propfind>'''


def account():
    config = configparser.ConfigParser(interpolation=None, strict=False)
    # The XDG spec treats unset, empty and relative values as unset.
    home = os.environ.get('XDG_CONFIG_HOME', '')
    config.read((Path(home) if os.path.isabs(home) else Path.home() / '.config') / 'Nextcloud/nextcloud.cfg')
    settings = config['Accounts']
    user = settings['0\\dav_user']
    return settings['0\\url'].rstrip('/'), user, settings.get('0\\webflow_user', user)


def read(url, headers=None, method='GET', body=None):
    request = Request(url, body, method=method, headers={'User-Agent': 'quickshell-calendar', **(headers or {})})
    with urlopen(request, timeout=15) as response:
        return response.read()


def parse_events(ics, color, start, end):
    for event in recurring_ical_events.of(Calendar.from_ical(ics)).between(start, end):
        if event.get('STATUS') != 'CANCELLED':
            moment = event.decoded('DTSTART')
            all_day = not isinstance(moment, datetime)
            if all_day:
                moment = datetime.combine(moment, time())
            elif moment.tzinfo:
                moment = moment.astimezone().replace(tzinfo=None)
            yield moment, all_day, str(event.get('SUMMARY') or 'Untitled'), color


def snapshot(events, now):
    events = sorted(events, key=lambda event: event[0])
    upcoming = [event for event in events if (event[0].date() >= now.date() if event[1] else event[0] >= now)]
    days = {}
    for start, _, _, color in events:
        colors = days.setdefault(start.strftime('%Y-%m-%d'), [])
        if color not in colors:
            colors.append(color)
    return {'days': days,
            'upcoming': [{'day': start.strftime('%a %b %-d'), 'time': '' if all_day else start.strftime('%H:%M'),
                          'title': title, 'color': color}
                         for start, all_day, title, color in upcoming[:LIMIT]]}


def sources(base, user, auth):
    home = f'{base}/remote.php/dav/calendars/{user}/'
    headers = {**auth, 'Depth': '1', 'Content-Type': 'application/xml'}
    for item in ElementTree.fromstring(read(home, headers, 'PROPFIND', PROPFIND)).iter(DAV + 'response'):
        color = item.findtext(f'.//{APPLE}calendar-color', '')[:7]
        feed = item.findtext(f'.//{SOURCE}/{DAV}href')
        if feed:
            yield feed.replace('webcal://', 'https://', 1), {}, color
        elif item.find(f'.//{DAV}resourcetype/{CALDAV}calendar') is not None:
            yield urljoin(home, item.findtext(DAV + 'href')) + '?export', auth, color


def load(source, start, end):
    url, headers, color = source
    # A feed that cannot be read or parsed is skipped, so the others still show.
    try:
        return list(parse_events(read(url, headers), color, start, end))
    except Exception:
        return []


def fetch(base, user, login, password, now):
    token = base64.b64encode(f'{login}:{password}'.encode()).decode()
    start, end = now - timedelta(days=31), now + timedelta(days=366)
    with ThreadPoolExecutor() as pool:
        results = pool.map(lambda source: load(source, start, end), sources(base, user, {'Authorization': 'Basic ' + token}))
    return [event for events in results for event in events]


def keyring_locked():
    """Whether the default collection, where `secret-tool store` saves, is locked. Reads a
    property, so it never prompts; False when that cannot be told."""
    try:
        result = subprocess.run(['busctl', '--user', '--timeout=2', '--json=short', 'call', 'org.freedesktop.secrets',
                                 '/org/freedesktop/secrets/aliases/default', 'org.freedesktop.DBus.Properties', 'Get',
                                 'ss', 'org.freedesktop.Secret.Collection', 'Locked'],
                                capture_output=True, text=True, timeout=5)
        return json.loads(result.stdout)['data'][0]['data'] is True
    except (OSError, subprocess.TimeoutExpired, ValueError, LookupError, TypeError):
        return False


def password():
    """The app password, '' when there is none, or None while the keyring stays locked.

    A locked keyring prompts to unlock; an unanswered prompt would hold the helper, and with it
    the calendar, until answered. A dismissed one reads as no password, so the lock is checked."""
    try:
        secret = subprocess.run(['secret-tool', 'lookup', 'service', SERVICE], capture_output=True, text=True,
                                timeout=KEYRING_TIMEOUT).stdout
    except subprocess.TimeoutExpired:
        return None
    except OSError:  # no secret-tool
        return ''
    return secret or (None if keyring_locked() else '')


def main():
    secret = password()
    if secret is None:
        return {'error': LOCKED}
    if not secret:
        return {'error': 'Add a Nextcloud app password to show events.'}
    now = datetime.now()
    try:
        return snapshot(fetch(*account(), secret.strip(), now), now)
    except HTTPError as error:
        return {'error': f'Nextcloud returned {error.code}.'}
    except (OSError, KeyError, HTTPException, configparser.Error, ElementTree.ParseError):
        return {'error': 'Could not reach Nextcloud.'}


if __name__ == '__main__':
    print(json.dumps(main()))
