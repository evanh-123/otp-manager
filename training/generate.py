"""Makes up emails for training: python3 generate.py COUNT SEED PROSE > emails.jsonl

PROSE is a file from real_text.py, for longer texts with other numbers in them.
Every email is put together from pieces, so names, numbers and layouts are all made up.
[a|b] in a piece picks one, and {name} fills in a value.
"""
import json, random, re, sys

R = random.Random(int(sys.argv[2]))
PROSE = [json.loads(line) for line in open(sys.argv[3])]
pick = R.choice

NAMES = "Sam Alex Kim Jo Priya Chen Maria Omar Lena Tom Ana Yuki Ben Fatima Leo Nina Ivan Zoe".split()
START = "Blue Nova Cloud Pixel Green Swift Red Data Bright Open True North Snap Home Pay Trip Work Game Fit Med Shop Bank Mail Play Code Photo Auto Air Deep Fox Oak Iron".split()
END = "ly ify Hub Box Base Cart Pay Desk Works Net Line Point Stream Space Labs Bird Kit Flow Wave Loop Bank Market Games Health Express One".split()
CITIES = ["Denver, CO 80202", "Austin, TX 78701", "London SW1A 1AA", "New York, NY 10001", "Seattle, WA 98109", "Dublin 2", "Toronto, ON M5V 2T6", "Berlin 10115", "San Jose, CA 95112", "Paris 75002", "Chicago, IL 60601", "Sydney NSW 2000"]
STREETS = "Main Oak Market Mission King Queen Lake Hill Park Station Castro Broad Union Elm".split()
MONTHS = "January February March April May June July August September October November December".split()
AGENTS = ["Chrome on Windows", "Safari on iPhone", "Firefox on Linux", "Edge on Windows 11", "an Android phone", "Chrome 131 on macOS", "a new device"]

def digits(n, first="0123456789"): return pick(first) + "".join(pick("0123456789") for _ in range(n - 1))
def letters(n, some="ABCDEFGHJKLMNPQRSTUVWXYZ23456789"):
    while True:
        text = "".join(pick(some) for _ in range(n))
        if any(c.isdigit() for c in text) and any(c.isalpha() for c in text): return text
def number(): return digits(R.randint(4, 10), "123456789")
def time(): return pick([f"{R.randint(1,12)}:{R.randint(0,59):02} {pick(['AM','PM','am','pm'])}", f"{R.randint(0,23):02}:{R.randint(0,59):02}", f"{R.randint(0,23):02}:{R.randint(0,59):02}:{R.randint(0,59):02} UTC"])
def date():
    d, m, y = R.randint(1, 28), R.randint(1, 12), R.randint(2023, 2029)
    return pick([f"{MONTHS[m-1]} {d}, {y}", f"{d} {MONTHS[m-1][:3]} {y}", f"{y}-{m:02}-{d:02}", f"{m}/{d}/{y}", f"{d}.{m}.{y}", f"{MONTHS[m-1][:3]} {d}", f"{MONTHS[m-1]} {y}"])
def service(): return pick([pick(START) + pick(END), pick(START) + " " + pick(END).capitalize(), pick(START)])
def money(): return pick(["${}", "{} USD", "€{}", "{} EUR", "£{}", "{}"]).format(pick([f"{R.randint(1,999)}.{R.randint(0,99):02}", f"{R.randint(1,9)},{R.randint(0,999):03}.00", str(R.randint(5, 20000))]))

def values(site):
    return {
        "site": lambda: site, "name": lambda: pick(NAMES), "n": number, "n4": lambda: digits(4), "n5": lambda: digits(5), "n6": lambda: digits(6), "n8": lambda: digits(8),
        "ref": lambda: pick([number(), letters(R.randint(5, 9)), pick("ABCRTQ") + digits(7), digits(4) + "-" + digits(4), digits(3) + "-" + digits(7)]),
        "promo": lambda: pick(["SAVE", "WINTER", "HELLO", "EXTRA", "VIP", "SPRING", "FLASH", "THANKS"]) + pick(["10", "15", "20", "25", "50", "2026", "2027"]),
        "min": lambda: str(pick([1, 2, 3, 5, 10, 15, 20, 30, 60])), "small": lambda: str(R.randint(2, 40)), "year": lambda: str(R.randint(2018, 2030)),
        "time": time, "date": date, "money": money, "agent": lambda: pick(AGENTS), "city": lambda: pick(CITIES), "ip": lambda: f"{pick(['203.0.113','198.51.100','192.0.2'])}.{R.randint(1,254)}",
        "mail": lambda: pick(["sam@example.com", "s***@example.com", "kim.lee@example.org", "jo99@example.net"]), "phone": lambda: pick(["1-800-555-0" + digits(3), "555 0" + digits(3), "(555) 010-" + digits(4), "+44 20 7946 0" + digits(3), "0800 555 0" + digits(3)]),
        "street": lambda: f"{R.randint(1, 9999)} {pick(STREETS)} {pick(['Street','St','Ave','Road','Blvd','Way','Lane'])}", "url": lambda: "https://example.com/" + letters(8).lower() + pick(["", "?code=" + digits(6), "/" + digits(6)]),
    }

def lines(text): return [line.replace("\\n", "\n") for line in text.split("\n")]

def fill(text, extra, site):
    known = values(site) | extra
    while "[" in text:
        text = re.sub(r"\[([^\[\]]*)\]", lambda m: pick(m[1].split("|")), text)
    return re.sub(r"\{(\w+)\}", lambda m: known[m[1]](), text)

# The code follows these, on the same line or on a line of its own.
LEAD = lines(r"""Your [{site} |][verification|security|login|sign-in|confirmation|access|authentication|one-time|single-use|activation|temporary|2FA|account|] [code|PIN|passcode|password] is[:|]
Your [{site} |][verification|security|login|log-in|sign in|confirmation|access|authentication|one-time|activation|] [code|PIN|passcode]:
[Here is|Here's|This is|Below is] your [{site} |][verification|login|one-time|confirmation|sign-in|temporary|] [code|passcode|PIN|password][:|]
[Enter|Use|Type|Copy|Paste|Submit|Provide] [this|the following|the|the below] [verification |security |one-time |login |confirmation |6-digit |4-digit |temporary |][code|passcode|PIN|number|digits] [to|in order to] [sign in|log in|continue|verify your account|confirm your email|finish signing up|complete your login|reset your password|approve the payment|activate your account|verify your identity|link your device][:|]
[Verification|Security|Login|Confirmation|Access|Activation|Authentication|One-time|Reset] [code|PIN|password|passcode][:| -|]
[Code|OTP|PIN|Passcode|CODE|Your OTP|One Time Password (OTP)|TAN|Token|Login token|2FA code][:| -| is| =|]
To [verify your email|sign in|log in|finish|confirm it's you|continue|complete setup|proceed|authorize this device], [enter|use|type|key in|input] [the code|this code|code|the number|]
[Please|Kindly|Simply|Just] [enter|use|type in] [the OTP|this code|this PIN|]
We [received|got] a request to [sign in to|access|log in to] your [{site} |][account|profile][. Use|. Enter|. Your code is|: enter] 
When [asked|prompted], [enter|type|give]
The [code|number|PIN|password] [you need|you asked for|for your login|for {site}|to unlock your account|for this session] is[:|]
[Someone|You] [tried|asked|requested] to [log in|sign in|reset your password]. [If this was you, |If it was you, ][enter|the code is|use|your code is]
[Go back to|Return to] [the app|your browser|{site}|the sign-in page] and [enter|type|paste][:|]
Your [one-time|temporary|new] [password|login|key] for {site}[:| is]
the code is
code is
your code[:|]
my code is
[Hey|Hi|Hello], your code is
Prove it's you [with|by entering|using]
[Confirm|Authorise|Approve|Unlock|Validate] [with|using|by typing]
[Match|Compare|Check] this number[:| with the one on your screen:]""")
# Many more ways to say it, put together from small parts. The code goes where the @ is.
DO = "enter|use|type|key in|fill in|punch in|copy|paste|provide|submit|supply|give|quote|input|put in|insert|write|send back|read out|present|show|tap in|repeat"
WHAT = "code|code|code|number|PIN|key|digits|password|token|passcode|secret|sequence|challenge"
KIND = "security|activation|unlock|release|approval|authentication|authorization|confirmation|verification|temporary|personal|access|sign-in|login|recovery|reset|pairing|linking|join|registration|one-time|single-use|entry|voting|delivery|payment|transfer|device|member|email|secret|new|weekly|identity|session|setup"
WHERE = "|[on|in|into|at] the [page|app|website|site|form|browser|screen|dialog|terminal|box|window|machine|portal|field][ you left open| where you started|]|when [asked|prompted]|on [your|that|the other] [phone|TV|laptop|tablet|computer|device]|to our agent|at the [door|desk|counter|kiosk|gate]"
GOAL = "|to [sign in|log in|continue|finish|go on|get in|join|start|register|approve it|confirm|authorize this|release the money|change your [email|password|number]|reset it|open it|unlock it|add this device|pair it|keep going|activate it|see your message|complete your order|accept the invitation|prove it's you|close your account|move your account]"
WHY = lines(r"""A [phone|laptop|tablet|TV|browser|new device] wants to [join|use|access] your account.
[Someone|{name}] [invited you to|shared] a [folder|vault|group|calendar|team].
You [asked|wanted] to [change your [email|password|phone number|address]|close your account|add a [card|payee|device]|raise your limit].
You're [sending|paying|moving] {money} to [{name}|{site}].
[Did you just try to sign in|Is this you|Was that you]?
[That's nearly it|Nearly there|One step to go|Last step].
[We've|We have] sent this to [check|confirm] your [address|email|inbox].
A [temporary|new|personal] [PIN|password|code|key] has been [issued|created|generated|made] for you.
Old: {mail}\nNew: {mail}
To open the [course|members|staff|customer] area you need a [key|code|password].
[Thank you for|Thanks for] [registering|joining|your registration|booking].""")
FREE = [f"[If [that's right|it was you|so|yes], |Please |Just |Simply |Now |Then |][{DO}] [the [{KIND}|] [{WHAT}]|[{WHAT}]|] @ [{WHERE}] [{GOAL}]", f"[{GOAL}], [{DO}] @ [{WHERE}]", f"[Your |The |][{KIND}] [{WHAT}][:| is|:| =| -] @", f"[Your |The |]{{site}} [{KIND}|] [{WHAT}][:| is] @",
    f"[Approve|Confirm|Release|Allow|Authorize|Join|Unlock|Open|Accept|Activate|Verify] [it |this |them |]with [[{WHAT}]|] @", f"[Your [{KIND}] [{WHAT}] is [below|here|ready].|[{DO}] [it|this|these digits] [{WHERE}] [{GOAL}].|]\n@", f"@\n[{DO}] [it|this|that] [{WHERE}] [{GOAL}]", f"[Yes|If yes|Approve|Allow][:|,] [{DO}] @\n[No|If not|Deny][:|,] [change your password|ignore this|call {{phone}}]",
    f"@ [confirms|verifies|unlocks|activates|opens|approves] your [email|account|phone|login|payment|membership|device|order]", f"[{WHAT}] for [the|your|my|our] [streaming thing|account|door|wifi|app|login|house|site|TV|bank|team page|course] is @", f"[{WHAT}] to [enter|use|type]: @", f"[We need you to|You have to|All you need to do is|It only takes a moment:] [{DO}] @ [{WHERE}]"]
FREE_ELSEWHERE = lines(r"""[Para|Si quieres] [autorizar|confirmar|aprobar|completar|recuperar|cambiar] [el pago|la transferencia|tu cuenta|tu contraseña|tu registro][ de {money}|], [escribe|introduce|usa|ingresa|indica|digita] [el código |la clave |] @[ en la página| en la app|].
[Su|Tu] [clave|clave dinámica|contraseña temporal|número de verificación|PIN] [es|:] @
[Pour|Afin de] [confirmer|valider|autoriser|finaliser|modifier] [votre virement|votre paiement|votre inscription|votre compte|votre mot de passe], [saisissez|recopiez|indiquez|renseignez|entrez|merci de saisir] [le code |] @[ sur le site| dans l'application|].
Il [suffit de|ne reste qu'à] [saisir|entrer|taper] @.
[Freigabe|Bestätigung|Anmeldung|Aktivierung] mit [dem Code |] @
Um [die Zahlung freizugeben|dein Passwort zu ändern|das Gerät hinzuzufügen|Ihr Konto zu aktivieren], [gib|geben Sie|tippe|nutze] [bitte |] @ [ein|auf der Website ein|in der App ein].
Per [confermare|autorizzare|completare] [il pagamento|la registrazione|l'accesso], [inserisci|digita|usa] @.
Para [confirmar|autorizar|concluir] [o pagamento|o cadastro|a troca de senha], [digite|informe|use] @.
Om [te bevestigen|je wachtwoord te wijzigen|de betaling goed te keuren], [vul|voer|typ] @ in.
Aby [potwierdzić|zmienić hasło|zatwierdzić płatność], [wpisz|podaj] @.
[Чтобы|Для того чтобы] [сбросить пароль|подтвердить платёж|войти|сменить почту], [введите|укажите] @[ на сайте| в приложении|].
[Ödemeyi onaylamak|Şifrenizi sıfırlamak|Kaydı tamamlamak] için @ [girin|yazın|kullanın].
[För att|For å] [bekräfta|godkjenne|logga in|bytte passord], [ange|skriv in|tast inn] @.
您正在[登录|修改密码|注册|付款|绑定手机]，[动态码|验证码|校验码|口令][：|为|]@，请[在{min}分钟内填写|勿告诉他人|尽快输入]。
[パスワードの再設定|お支払いの確認|ログイン|登録の完了]には、[次の番号|以下の番号|番号]を[画面に|]入力してください。\n@
[비밀번호 재설정|결제 승인|로그인|회원가입]을 위해 [아래 번호|다음 번호|번호]를 입력해 주세요.\n@
[認証番号|暗証番号|確認番号][：|は]@""")

# And these come after it.
AFTER = lines(r"""is your [{site} |][verification |security |login |one-time |confirmation |access |sign-in |][code|PIN|password|passcode|OTP][.|]
is [the|your] code [for|to] [{site}|sign in|log in|verify your email|continue|confirm]
to [sign in|log in|verify your account|continue|confirm your email|finish signing up|reset your password|get started][.|]
is what you need to [log in|finish|get back in|sign in].
[- |]use this to [sign in|verify it's you|log in to {site}]
as your [{site} |][login|security|one-time] [code|password|PIN]""")
TAIL = lines(r"""[This|The] [code|PIN|password|OTP] [expires|will expire|is valid|is good|works] [in|for] {min} [minutes|min|mins].
It [expires|stops working|is valid until|will expire at] {time}.
[Valid|Good] for {min} [minutes|min|hours].
[Do not|Don't|Never] share [this|this code|it|your code] with anyone[, even {site} staff|]. 
If you didn't [request|ask for] this, [ignore this email|you can safely ignore this|please contact us|change your password|call {phone}].
[Didn't request this|Not you|Wasn't you]? [Ignore this email|Let us know|Secure your account at {url}].
Requested [from|on] [{agent}|{date}|{city}|{ip}][ at {time}|].
[Device|Browser]: {agent}\nLocation: {city}\nIP[ address|]: {ip}\nTime: {date} {time}
[Reference|Request ID|Ticket|Case|Ref|Customer|Account number][: | |# ]{ref}
Amount: {money}
You can also [click|use] this link: {url}
[Need help|Questions]? [Call {phone}|Write to {mail}|Visit {url}|Contact support].
[Account|Username|Email]: {mail}
We'll never ask for this code by phone or text.""")
OPEN = lines(r"""[Hi|Hello|Hey|Dear|Good morning|Welcome] {name}[,|!|]
[Hi|Hello|Dear customer|Hi there|Hey there|Dear user][,|!]
Thanks for [signing up|joining|creating an account|registering][ with {site}|]!
Welcome to {site}[!|.] [We're glad you're here.|]
{site}
[Verify your email address|Sign-in attempt|Confirm your email|Security check|Log in to {site}|One last step|Account verification]
We [noticed|detected|saw] a [new |]sign[-| ]in [attempt |][from|on] {agent}[ near {city}|].
[A|Your] [payment|transfer|purchase] of {money} [to {site} |][needs your approval|is waiting].
[You're|You are] [almost there|nearly done|one step away].
[We need|We just need] to [make sure it's you|confirm this address belongs to you|check that this is your email].
Order {ref} is on hold until you verify your account.
[Your card|The card] ending [in |]{n4} was added on {date}.""")
CLOSE = lines(r"""[Thanks|Thank you|Cheers|Best|Regards|Sincerely|See you soon][,|!]\n[The {site} [team|Team|crew]|{site}|{site} Support|{name}]
© {year} {site}[, Inc.| Ltd|][. All rights reserved.|]
{site}[, Inc.| Ltd| GmbH|], {street}, {city}
[This email was sent to|Sent to|You received this because you use] {mail}[ on {date}|].
[Unsubscribe|Privacy|Help|Terms] | [Help|Terms|Contact|Privacy]
Company [number|no.] {n8}
{site} | {phone}
Sent from my [iPhone|phone]""")
SUBJECT = lines(r"""[Your|] {site} [verification|security|login|sign-in|confirmation|access|one-time] [code|PIN|passcode|password]
[Your|Here's your] [verification|security|login|sign-in|confirmation|one-time|temporary|] [code|PIN|passcode]
[Verify|Confirm] your [email|email address|account|identity|new device|login]
[Sign in to|Log in to|Welcome to|Finish signing up for|Your code for] {site}
[Security alert|Action required|Important|Quick check|Just one more step|New sign-in request|Login attempt|Is this you?|Password reset|Payment authorization|{site}]
[|test|hi|code|hello|(no subject)|fyi|otp|Fwd: your code|Re: code]""")
WITHCODE = lines(r"""{code} is your [{site} |][verification |login |security |][code|PIN]
Your [{site} |][login |sign-in |verification |][code|OTP|PIN][:| is] {code}
{site}[:| -] {code}
{code} - {site} [login|verification|code]
[Use|Enter] {code} to [log in|sign in|verify]
[{site}] {code}[ is your code|]""")

# Subject, words before, words after, closing words.
OTHER = [
    ("[Tu código|Código de verificación|Verifica tu cuenta|Inicio de sesión|Código de seguridad]", "Tu código [de verificación |de seguridad |de acceso |]es[:|]\n[Usa|Introduce|Ingresa|Escribe] [el código|este código|el siguiente código|la clave|el PIN][ para [iniciar sesión|continuar|verificar tu cuenta]|][:|]\n[Código|Clave|PIN|Contraseña temporal][:|]\nHola {name}, tu [código|clave|pin] es", "es tu código[ de {site}|].\npara [iniciar sesión|entrar|verificar tu correo|continuar].", "[Caduca|Vence] en {min} minutos.\nNo lo compartas con nadie.\nSi no lo solicitaste, ignora este correo.\nPedido {n}\nGracias,\nEl equipo de {site}"),
    ("[Seu código|Código de verificação|Confirme seu e-mail|Acesso à conta]", "[Seu|O seu] código [de verificação |de acceso |de segurança |]é[:|]\n[Use|Digite|Insira|Informe] [o código|este código|a senha|o PIN][ para [entrar|continuar|confirmar sua conta]|][:|]\n[Código|Senha|Token][:|]", "é o seu código[ {site}|].\npara [entrar|acessar sua conta|confirmar].", "Expira em {min} minutos.\nNão compartilhe com ninguém.\nPedido {n}\nEquipe {site}"),
    ("[Votre code|Code de vérification|Connexion à {site}|Confirmez votre adresse|Code de sécurité]", "Votre code [de vérification |de connexion |de sécurité |de confirmation |]est[ :|]\n[Voici|Saisissez|Entrez|Utilisez] [votre code|ce code|le code|le code suivant][ pour [vous connecter|continuer|valider votre compte]|][ :|]\n[Code|Mot de passe temporaire|Code confidentiel] :", "est votre code[ {site}|].\npour [vous connecter|continuer|confirmer votre e-mail].", "Il expire dans {min} minutes.\nNe le partagez avec personne.\nCommande n° {n}\nL'équipe {site}\n75002 Paris"),
    ("[Ihr Code|Dein Code|Bestätigungscode|Anmeldung bei {site}|Sicherheitscode|E-Mail bestätigen]", "[Ihr|Dein] [Bestätigungscode|Sicherheitscode|Anmeldecode|Code|Einmalpasswort|Zugangscode] [lautet|ist][:|]\n[Geben Sie|Gib|Nutze|Verwende] [diesen Code|den Code|folgenden Code|die PIN][ ein|][, um [fortzufahren|dich anzumelden|Ihr Konto zu bestätigen]|][:|]\n[Code|TAN|PIN|Bestätigungscode|Einmalcode]:", "ist [Ihr|dein] [Code|Bestätigungscode|Anmeldecode][ für {site}|].\neingeben, um [dich anzumelden|fortzufahren].", "Gültig für {min} Minuten.\nGeben Sie den Code nicht weiter.\nKundennummer {n8}\nViele Grüße\n{site} GmbH, 10115 Berlin"),
    ("[Il tuo codice|Codice di verifica|Accesso a {site}|Conferma la tua email]", "Il tuo codice [di verifica |di accesso |di sicurezza |]è[:|]\n[Inserisci|Usa|Digita] [il codice|questo codice|il PIN][ per [accedere|continuare|confermare]|][:|]\nCodice[:|]", "è il tuo codice[ {site}|].\nper [accedere|completare la registrazione].", "Scade tra {min} minuti.\nNon condividerlo con nessuno.\nOrdine {n}\nIl team {site}"),
    ("[Je code|Verificatiecode|Inloggen bij {site}|Bevestig je e-mail]", "[Je|Uw] [code|verificatiecode|inlogcode|beveiligingscode] is[:|]\n[Gebruik|Voer|Typ] [deze code|de code|code][ om [in te loggen|verder te gaan]|][:|]\n[Code|Verificatiecode]:", "is [je|uw] [code|inlogcode].\nom in te loggen.", "Geldig voor {min} minuten.\nDeel deze code niet.\nBestelnummer {n}\nTeam {site}"),
    ("[Twój kod|Kod weryfikacyjny|Logowanie do {site}]", "[Twój|Oto Twój] kod [weryfikacyjny |logowania |][to|]:\n[Wpisz|Użyj|Podaj] [kod|ten kod|kodu][:|]\nKod[:|]", "to Twój kod[ {site}|].\naby się zalogować.", "Kod jest ważny {min} minut.\nNie udostępniaj go nikomu.\nZamówienie {n}\nZespół {site}"),
    ("[Doğrulama kodu|{site} giriş kodu|Hesabını doğrula]", "[Doğrulama|Giriş|Onay|Güvenlik] kodunuz[:|]\n[Kod|Şifre|Tek kullanımlık şifre][:|]\nGiriş yapmak için [şu kodu girin|kodu kullanın][:|]", "[doğrulama|giriş] kodunuzdur.\nkodu ile giriş yapın.", "Kod {min} dakika geçerlidir.\nKimseyle paylaşmayın.\nSipariş {n}"),
    ("[Код подтверждения|Вход в {site}|Ваш код|Подтвердите почту]", "[Ваш код|Код|Код подтверждения|Ваш код для входа|Одноразовый пароль][:| —]\n[Введите|Используйте|Укажите] [код|этот код|пароль][:|]\nДля входа введите [код|]", "— ваш код[ для {site}|].\nдля [входа|подтверждения].", "Код действует {min} минут.\nНе сообщайте его никому.\nЗаказ {n}\nКоманда {site}"),
    ("[Din kod|Bekreft e-posten din|Verifieringskod|Din bekræftelseskode|Logg inn på {site}]", "[Din|Her er din|Här är din] [kod|kode|verifieringskod|engångskod|engangskode|bekræftelseskode] [är|er|][:|]\n[Ange|Skriv inn|Indtast|Bruk|Använd] [koden|denne koden|koden|kode][:|]\n[Kod|Kode|Engangskode][:|]", "[är din kod|er koden din|er din kode].\n[för att logga in|for å logge inn|for at logge ind].", "[Koden gäller i|Koden er gyldig i|Koden udløber om] {min} [minuter|minutter].\n[Dela den inte med någon|Ikke del den med noen|Del den ikke med nogen].\nOrdre {n}"),
    ("[验证码|您的验证码|登录验证|{site} 安全代码|邮箱验证]", "[您的|你的|][验证码|动态密码|校验码|登录码|确认码][是|为|：|:|是：]\n[请输入|请使用|输入][验证码|以下验证码|代码][：|]\n【{site}】验证码[：|]", "[是您的验证码|为您的登录验证码]。\n（{site}验证码）", "{min}分钟内有效。\n请勿泄露给他人。\n如非本人操作，请忽略本邮件。\n订单号 {n}"),
    ("[認証コード|確認コード|ログインコード|{site}ワンタイムパスワード|メールアドレスの確認]", "[認証コード|確認コード|ログインコード|パスコード|ワンタイムパスワード|セキュリティコード][は|：|:|]\n[以下の|次の][認証コード|確認コード|コード|番号]を[入力してください|ご入力ください][。|：]", "[が認証コードです|を入力してください|が確認コードです]。", "有効期限は{min}分です。\n他の人に教えないでください。\n注文番号 {n}"),
    ("[인증번호|인증 코드|로그인 코드|{site} 이메일 인증]", "[인증번호|인증 코드|확인 코드|일회용 비밀번호|보안 코드][는|:|]\n[아래|다음] [인증번호|코드]를 입력[하세요|해 주세요][.|:]", "[입니다|를 입력하세요].", "{min}분 동안 유효합니다.\n다른 사람에게 알려주지 마세요.\n주문번호 {n}"),
]

NONE = lines(r"""[Your order|Order confirmation|Order {ref}]|||[Thanks for your order|We got your order|Your order is confirmed]! Order [number|no.|#|code|][: ]{ref}. Total {money}.[ Your confirmation code is on the receipt.|][ Arriving {date}.|] [Verify your address in your account.|]
[Shipped|Your package is on its way|Delivery update]|||[Tracking|Tracking number|Tracking code|Parcel|Shipment][: | ]{n}. [Delivery|Arrives] {date} [before|by] {time}. [Carrier code {n4}.|Questions? Call {phone}.]
[Save {small}% today|Flash sale|Don't miss out|A gift for you]|||[Use|Enter|Apply] [code|promo code|coupon|coupon code] {promo} at checkout for {small}% off. [Ends {date}.|Terms apply.]
[A code for you|Special offer|Your discount]|||Your [discount|promo|voucher|coupon|referral|gift card|invite] code is[:|] [{promo}|{ref}|{n6}|{n5}]. [Worth {money}.|Valid until {date}.|Share it with friends.]
[Statement ready|Your bill|Payment due|Account summary]|||[Sign in|Log in] to [view|see] your statement. Account [number|] [ending |ending in |]{n4}. [Balance|Amount due|Minimum payment]: {money}. Due {date}. [Customer|Client] [number|code|ID] {n8}.
[Invoice {ref}|Receipt|Payment received]|||[Invoice|Receipt] [number |no. |#|]{ref}\n[Date|Issued]: {date}\nTotal: {money}\n[Sort code {n6}, account {n8}.|Card ending {n4}.|PO {n5}]\n[Verify your billing details.|Thank you.]
[Flight confirmed|Your trip|Booking confirmation|Check-in is open]|||[Confirmation code|Booking reference|Reservation code|PNR|Record locator][: | is ]{ref}. Flight {n4}, [gate {small}|seat {small}C|terminal {small}]. [Departs|Boarding] {time} on {date}.
[Your reservation|Table booked|See you soon]|||[Confirmation|Reservation|Booking] [number|code|ID][: | ]{ref}. {date} at {time}. To cancel call {phone}. [Room {n4}.|{street}.]
[New sign-in|Security alert|New device|Login notification]|||[We noticed a new|There was a new|New] [sign-in|login] [to your account|] from {agent} [near {city}|] on {date} at {time}. IP {ip}. [If this was you, ignore this email.|If this wasn't you, change your password.|Request {n}.]
[Password changed|Your password was updated|Two-factor authentication enabled|Your verification is complete]|||Your [password was changed|two-factor authentication is on|account was verified|recovery email was updated|PIN was changed] on {date} at {time}. [Case|Request|Reference] [number |]{ref}. [Not you? Call {phone}.|]
[Reset your password|Verify your email|Confirm your subscription|Your sign-in link|Magic link]|||[Click|Tap|Use] the [button|link] [below |][to verify your email address|to reset your password|to sign in|to log in]: {url}\n[The link expires in {min} minutes.|The link works once.] [Request {ref}.|{street}, {city}|]
[Invitation: {site} sync|Meeting|Webinar tomorrow|Join us]|||[Meeting|Webinar|Conference] ID: {n}\n[Passcode|Password|Access code|PIN]: [{n6}|{ref}]\n[When|Time]: {date} {time}\n[Dial in: {phone}|Join: {url}]
[Build passed|Issue {n5}|PR {n4}|Weekly report|Release notes]|||[Pull request|Issue|Ticket|Commit|Build] [#|]{n} [was merged|is closed|passed in {small} minutes|needs review]. [Fixed the login code path.|Refactored authentication code.|{n4} tests passed.|Code coverage {small}%.|Version {year}.{small} is out.]
[Lunch?|Hey|Re: plans|Tonight|Quick question]|||[Are you free|Can you come|Want to meet] at {time}? [I'm at {street}.|My number is {phone}.|Bring {n4} chairs, just kidding.|The place opened in {year}.|Room {n4}.]
[Newsletter|This week|Top stories|Jobs for you]|||[{n5} people read this.|{n4} new jobs near {city}.|In {year}, {n6} users switched.] [Learn to code in {small} days.|How authentication works.|Why one-time passwords matter.|Security tips.] Read more: {url}
[Support ticket {ref}|Your request|Case closed]|||[Ticket|Case|Request] [ID|number|#][: | ]{ref}[ has been updated| is closed| was received]. [Customer cannot log in, code not working.|We answer within {small} hours.|Verification emails are delayed.|]
[Points update|Your rewards|Membership]|||You [have|earned] {n4} points. Member [number|ID|no.] {n8}. [Sign in to redeem.|Expires {date}.|Gift card PIN {n4}.]
[Statement of work|Agreement|Policy update|Terms]|||[We updated our privacy policy on {date}.|Policy number {ref}.|Section {n4} covers security codes.] {site}, {street}, {city}. [Company number {n8}.|]
[House|Listing|Property alert|For rent]|||{small} bed, {n4} sq ft, {money}. [Zip|Zip code|Postal code|Area code] {n5}. [Built in {year}.|Call {phone}.|Listing {n}.]
[Appointment|Lab results|Prescription]|||[Your appointment is on {date} at {time}.|Your results are ready. Log in to view them.|Rx {n} is ready.] [Patient|Record|Member] [ID|number] {n}. [Suite {n4}, {street}|{phone}]
[Tu pedido|Factura {n}|Oferta]|||[Pedido|Número de pedido|Factura|Código de seguimiento|Código postal|Código de cliente|Código promocional][: | ][{n}|{promo}]. [Total {money}.|Entrega el {date}.] [Inicia sesión para verlo.|]
[Votre commande|Facture {n}|Offre]|||[Commande|Facture|Numéro de suivi|Code postal|Code client|Code promo][ : | ][{n}|{promo}]. [Total {money}.|Livraison le {date}.] [Connectez-vous pour la voir.|]
[Ihre Bestellung|Rechnung {n}|Angebot]|||[Bestellung|Bestellnummer|Rechnungsnummer|Sendungsnummer|Postleitzahl|Kundennummer|Gutscheincode][: | ][{n}|{promo}]. [Summe {money}.|Lieferung am {date}.] [Melden Sie sich an, um sie zu sehen.|]
[Il tuo ordine|Je bestelling|Twoje zamówienie|Siparişiniz|Ваш заказ|Din order]|||[Ordine|Codice sconto|Bestelnummer|Postcode|Numer zamówienia|Kod pocztowy|Kod rabatowy|Sipariş no|Заказ|Почтовый индекс|Промокод|Ordernummer|Postnummer|Rabattkod][: | ][{n}|{promo}|{n5}]. {money}. {date}
[您的订单|ご注文|주문 안내]|||[订单号|快递单号|邮政编码|优惠码|注文番号|郵便番号|クーポンコード|お客様番号|주문번호|운송장 번호|우편번호|쿠폰 코드][：|: ][{n}|{promo}|{n6}]。{date}
[Router setup|Setup guide|Your new device]|||[Model|Serial number|Product code|Port|Firmware][: | ][{ref}|{n}]. [Default password is on the label.|Log in at {ip}.|Error code {n4} means no signal.] Support {phone}.
[Donation|Charity run|School news|Club]|||We raised {money} [so far|this year]! Goal {n5}. [Text HELP to {n5}.|Registration number {n6}.] {date}, {time}.
[Market update|Your portfolio|Trade executed]|||[Bought|Sold] {small} shares at {money}. [Order|Trade] [ID|number] {n}. [Volume {n6}.|Log in for details.]""")

TECH = "HTML5 ES2022 MP3 MP4 WIFI6 USB3 IPV6 UTF8 SHA256 AES256 KB5031 H264 COVID19 GPT4 RTX4090 PS5 WEB3 B2B24 CES2027 EXPO2026 A320 B737 M4A1 X86 ARM64 CO2 VAT20 Q42026 FY2027 ISO27001 RFC6238".split()

THINGS = """population score meter serial distance calories views downloads visitors votes model part item size weight altitude row page chapter episode lap bus train bay locker plot unit block floor batch lot policy licence membership subscription contract application enrolment student employee vendor asset device sensor job shift route truck plate engine barcode catalogue recipe photo song level rank budget salary rent deposit fee fine balance limit speed pressure voltage port version""".split()
CODES = "order product error area zip postal tracking store dress discount referral status country tax source colour vendor department branch sort swift course exit".split()

NEWS = lines(r"""[How to|Why you should|When to|How I] [actually |finally |really |][start|grow|sell|plan|fix|build|leave] [your|a|my] [business|garden|shop|podcast|career|home|channel] in {year}[.|?|!| (full guide)| (beginner checklist)]
[And |]{year} is [just|only] {small} [days|weeks|months] away.
[Happy|Good] [Monday|Friday|morning|New Year][,| to] [friends|everyone|{name}|good people of this list][!|.]
[Loads of|Most|So many] [people|beginners|readers] [ask|are looking|think you need] [me about this|to finally start|{money} to start].
[In|By|Since|Back in|Until] {year}[,|] [we were two people in a garage|I had no idea what I was doing|we've helped {n4} families|everything changed|prices went up|I sold {n4} of them].
{small}[-|.|)] [Account|Tools|Supplies|Budget|Research|Shipping]: [this costs {money} a month|you only need tape, labels and boxes|it takes a few days to get verified|get this open first|it shows charts for every product].
[Get started|Sign up|Join|Start selling|Click here|Watch the full course] [today|right away|for free|now] and [save hours|get {small} weeks free|see what happens].
[Our|The] {year} [collection|season|planner|edition|report|conference|calendar|price list] is [here|out|open|nearly full].
[More than|Around|Over|Nearly|Last week] {n5} [people|readers|members|listeners|creators|families] [use|read|joined|watched|voted for] [this|it|us|the show].
[The|A] [house|race|law|album|car|film|bridge|company] [from|of|built in|founded in] {year} [still holds up|changed everything|is back|is worth a look].
You [get|got|received|are receiving] this [email|letter|] because you [bought something from us|signed up|have an account|got a product from {name}]. Unsubscribe
We raised {n5} [last year|in {year}|so far]. Thank you.
[Your account|Nothing] [is ready|changes for you|needs to be done]. [No password needed.|Log in as usual.|Verified sellers get more.]
{street}, {city}[-{n4}|][, USA|]
Copyright {year} {site}""")

ONLY_LINE = ("[Here is|Here's|This is] [the code|it|what you need][:|.]\n[Copy|Use|Enter|Paste] [this|it|the number|the digits] [below|in your browser|on the sign-in page|where you were asked][:|.]\n[Number|Digits|Verification|Sign-in|Login][:|]\n").split("\n")

def make_code():
    """How it looks in the email, and what should be copied."""
    kind = R.random()
    n = R.choices([4, 5, 6, 7, 8], [22, 14, 48, 6, 10])[0]
    if kind < .76:
        code = digits(n); return code, code
    if kind < .84:
        code = digits(6); return code[:3] + pick([" ", "-", " "]) + code[3:], code
    if kind < .86:
        code = digits(8); return code[:4] + pick([" ", "-"]) + code[4:], code
    if kind < .89:
        code = digits(pick([4, 5, 6, 6])); return pick([" ", "  ", "\n"]).join(code), code
    if kind < .91:
        code = digits(6); return pick("GAFMT") + "-" + code, code
    if kind < .97:
        code = letters(pick([5, 6, 6, 7, 8])); return code, code
    code = letters(pick([6, 8])); half = len(code) // 2; code = code[:half] + "-" + code[half:]
    return code, code

def some(lines, most): return R.sample(lines, R.randint(0, min(most, len(lines))))

def signing_in(site):
    shown, code = make_code()
    extra = {"code": lambda: shown.replace("\n", "")}
    if R.random() < .3:
        subject, lead, after, tail = pick(OTHER)
        lead, after, tail = lead.split("\n"), after.split("\n"), tail.split("\n")
        opening, closing = [], tail
        if R.random() < .3: subject = pick(SUBJECT)
    else:
        subject, lead, after, tail, opening, closing = pick(SUBJECT), LEAD, AFTER, TAIL, OPEN, CLOSE
        if R.random() < .12: lead = ONLY_LINE
    if R.random() < .2 and "\n" not in shown: subject = pick(WITHCODE)
    wrap = pick(["{}"] * 14 + ["*{}*", "**{}**", "[{}]", '"{}"', "({})", "{}.", "{}.", "{}."]).format(shown)
    form = R.random()
    if "\n" in shown or form < .42:
        main = pick(lead) + pick(["\n", "\n\n", "\n\n   "]) + (shown if "\n" in shown else pick([shown, shown, wrap]))
    elif form < .78:
        main = pick(lead) + pick([" ", " ", "  ", " | "]) + wrap
    elif form < .93:
        main = shown + " " + pick(after)
    else:
        main = shown
        if R.random() < .5 and opening: main = pick(opening) + "\n\n" + shown
    if R.random() < .5 and "\n" not in shown:
        if opening:
            main = pick(FREE).replace("@", shown)
            if R.random() < .5: opening = WHY
        elif R.random() < .6:
            main = pick(FREE_ELSEWHERE).replace("@", shown)
    main = main.replace("[" + shown + "]", "\x01" + shown + "\x02")
    short = R.random() < .22
    parts = ([] if short else some(opening, 3)) + [main] + ([] if short else some(tail, 4)) + ([] if short or closing is tail else some(closing, 3))
    if R.random() < .2: R.shuffle(parts)
    if R.random() < .12: parts.insert(R.randint(0, len(parts)), f"[Your |The |]{pick(THINGS)} [is|number|no.|ID|:|] [{{n}}|{{n4}}|{{n5}}].")
    # Some services put the code in the middle of a long and friendly letter.
    if R.random() < .4:
        for _ in range(R.randint(1, 4)): parts.insert(R.randint(0, len(parts)), paragraph(site))
        if R.random() < .3: subject = pick(["Welcome to the {site} family", "Hello from {site}", "Your {site} account", "A quick check", "You're in", "One more thing, {name}", "Welcome", "Getting started with {site}", "{site} newsletter", pick(NEWS)])
    space = pick(["\n", "\n\n", "\n\n", " "])
    text = fill(space.join(parts), extra, site).replace("\x01", "[").replace("\x02", "]")
    subject = fill(subject, extra, site)[:90]
    if main == shown and len(text) < 40 and not re.search("[a-zA-Z]{4}", subject): subject = "Your code"
    if R.random() < .04: text = text.upper()
    if R.random() < .06: text = text.lower() if code.isdigit() else text
    return subject, text, code

LETTER = lines(r"""We're so [happy|glad] you're here.
Our [team|bakers|drivers|editors|support people] [look at|answer|read|check] every [order|message|sign-in|question] [by hand|within {small} hours|from a new place].
[Yesterday|Last week|This year] [around|about|over|more than] {n4} people [did the same|joined us|had to do this too|asked for this].
Most people [like Thursdays|start with the calendar|pick the small box|never look back].
[After that|Then|Next] you can [pick a delivery day|invite your friends|choose a plan|look around|set up your profile].
[Orders|Deliveries|Plans] over {small} [ship free|are cheaper] until [the end of January {year}|{date}].
You can [leave|stop|change this] at any time.
[Regards|See you soon|Until next time], {site}, [founded|since] {year}, {street}
While you're here: {site} {year} is out, with {n4} [templates|recipes|songs|maps].
[Im|Seit|Bis] {year} [haben|sind|machen] [schon |über |]{n4} [Mitglieder|Menschen|Kunden] [mit|dabei|uns abonniert]. [Danke!|Melden Sie sich früh an.|Die Beiträge finden Sie im Portal.]
[Rückblick|Ausblick|Programm|Kurse] {year}. [Liebe Leser|Liebes Mitglied|Hallo zusammen], {year} war ein gutes Jahr.
[Depuis|En|L'année] {year}[,|] [nous avons aidé {n4} familles|{n4} nouveaux titres|tout a changé|commence fort]. [Bonjour à tous.|À bientôt !|Merci.]
[Desde|En|Cerramos] {year}[,|] [ya somos {n4} socios|abrimos una tienda nueva|suben los precios]. [Hola a todos.|Gracias.|Nos vemos pronto.]
[Dal|Nel|Sinds|W roku|В] {year}[,|] {n4} [iscritti|clienti|leden|osób|человек]. [Grazie!|Bedankt!|Dziękujemy!|Спасибо!]""")

def paragraph(site):
    """Part of a longer text, which can have years, sums and other numbers."""
    if R.random() < .75: return " ".join(R.sample(NEWS + LETTER, R.randint(1, 3)))
    pieces = pick(PROSE)["text"].split("\n\n")
    at = R.randrange(len(pieces))
    return re.sub(r"[\[\]{}]", "", "\n\n".join(pieces[at:at + R.randint(1, 3)])[:900])

def something_else(site):
    kind = R.random()
    if kind < .22:
        email = pick(PROSE)
        return email["subject"], email["text"], ""
    if kind < .42:
        parts = R.sample(pick([NEWS, NEWS + LETTER, LETTER]), R.randint(2, 9))
        if R.random() < .3: parts.insert(R.randint(0, len(parts)), paragraph(site))
        subject = pick([parts[0], pick(NEWS), pick(LETTER), "Newsletter", "This week at {site}"])
        return fill(subject, {}, site)[:90], fill(pick(["\n", "\n\n", " "]).join(parts), {}, site), ""
    subject, text = pick(NONE).split("|||")
    if R.random() < .1:
        # The words of a login email, but about a number that is no code.
        text = pick(["[Order|Case|Ticket|Account|Customer|Member|Request|Invoice|Card ending in] [number |ID |no. |]{n}", "{street}, {city}", "{date} {time}", "Call {phone}"])
        subject = pick(["[Verify|Confirm] your [email|account]", "Sign-in link", "Finish signing up for {site}", "Security alert"])
        text = pick(["[Click|Tap] [the button|here] to [verify your account|sign in|log in|reset your password].", "Your account is verified.", "You signed in.", "Your code expired. Request a new one in the app.", "We sent the code to your phone."]) + "\n" + text
    if R.random() < .07: text += f" [New|About|With|Using|Learn] {pick(TECH)}[ and {pick(TECH)}|][ explained| support| features| in [VS Code|your code|login apps]|]."
    if R.random() < .25:
        text += "\n" * R.randint(0, 1) + " " + " ".join(pick([f"[The |Your |]{pick(THINGS)} [is|was|number|no.|ID|:|] [{{n}}|{{n4}}|{{n5}}|{{n6}}|{{ref}}].", f"[Your |The |]{pick(CODES)} code[:| is|] [{{n}}|{{n4}}|{{n5}}|{{ref}}].", f"[{{n4}}|{{n5}}|{{n6}}] [{pick(THINGS)}s|people|items|files|members|km|words] [so far|this week|in total|were checked|]."]) for _ in range(R.randint(1, 3)))
    parts = some(OPEN[:3] + OPEN[4:5], 1) + [text]
    if R.random() < .3: parts.append(pick(NONE).split("|||")[1])
    parts += some(CLOSE, 3)
    if R.random() < .15: parts += [pick(["Never share your password.", "Verify your account to unlock all features.", "Keep your login code safe.", "Turn on two-step verification.", "We will never ask for your PIN."])]
    text = fill(pick(["\n", "\n\n", " "]).join(parts), {}, site)
    if R.random() < .04: text = text.upper()
    return fill(subject, {}, site), text, ""

for _ in range(int(sys.argv[1])):
    subject, text, code = (signing_in if R.random() < .5 else something_else)(service())
    print(json.dumps({"subject": subject, "text": text, "code": code}, ensure_ascii=False))
