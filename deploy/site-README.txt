{name}: a website you can host anywhere
========================================

This folder is a complete chatbot. It needs no server program and no database, only a place that
serves files over https. Test it here first:

    python3 -m http.server 8000        then open http://localhost:8000

GitHub Pages
    gh repo create {id} --public --source . --push      (after: git init && git add -A && git commit -m "Publish bot")
    gh api -X POST repos/{owner}/{id}/pages -f "source[branch]=main" -f "source[path]=/"

Amazon S3
    aws s3 sync . s3://YOUR-BUCKET/{id}/ --exclude ".git/*"

Any web server (Apache, nginx, cPanel)
    Copy the folder into the site, for example /var/www/html/{id}/

Add it to another website as a chat button. Paste this before </body>, with your own address:

    <script src="https://YOUR-SITE/{id}/embed.js" defer></script>
