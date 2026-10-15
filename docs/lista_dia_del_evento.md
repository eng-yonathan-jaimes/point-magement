# Lista de verificación: pruebas en el lugar y día del evento

Para el equipo organizador. Imprímala y marque cada casilla. Las pruebas de la
primera parte se hacen **una semana antes**, en el lugar del evento, con los
teléfonos y las camisetas reales, para que quede tiempo de corregir lo que
falle.

---

## 1. Una semana antes: pruebas en el lugar

**Quiénes:** quien administra el sistema y dos o tres colaboradores con sus
teléfonos. **Qué llevar:** todas las camisetas de prueba con chip, un
teléfono de cada modelo que se usará, cargadores.

- [ ] **Lectura de chips en cada modelo de teléfono**
  - Acerque el teléfono a la camiseta puesta, por fuera de la tela.
  - Anote a qué distancia lee: ______ cm. Si hay que tocar la tela, avise.
  - Repita con una camiseta que ya se haya lavado.
  - Haga 100 lecturas seguidas y cronométrelas: ______ segundos en total.
    Ninguna debe fallar ni repetirse.
- [ ] **Señal en cada lugar de actividad**, a la hora real en que se hará
  - Lugar: __________ Señal móvil: ____ barras. Wi-Fi: sí / no.
  - Lugar: __________ Señal móvil: ____ barras. Wi-Fi: sí / no.
  - Donde no haya señal, el teléfono sigue registrando y envía después: no es
    un problema, pero conviene saberlo.
- [ ] **Red lenta**
  - Ponga un teléfono en una red lenta y otro en una buena. Que los dos
    registren a personas distintas en la misma actividad por orden de llegada.
  - Lo esperado: el puesto sigue el orden real en que se acercó cada
    camiseta, no el orden en que llegó al servidor.
- [ ] **Sin conexión**
  - En plena actividad, ponga un teléfono en modo avión y siga registrando.
    La barra de arriba dice «Sin conexión · N por enviar».
  - Quite el modo avión. En segundos debe decir «Al día» y los puntos deben
    aparecer en «Participantes» y en la tabla.
  - Pida al administrador del sistema que confirme que la comprobación del
    servidor sale vacía (`SELECT * FROM check_invariants();`).
- [ ] **Hora del teléfono equivocada**
  - Con la aplicación abierta, cambie la hora del teléfono en unos minutos y
    registre a alguien.
  - Lo esperado: la hora del registro sale bien de todas formas; el teléfono
    no usa su reloj para eso.
- [ ] **Batería**
  - Deje un teléfono cuatro horas con la pantalla encendida en «Registrar».
  - Batería al empezar: ____ %. Al terminar: ____ %. Si baja de 30 %,
    lleve baterías externas el día del evento.
- [ ] **Ensayo general** con los colaboradores reales y en español
  - Corra una actividad de escaneo, una por número escrito y una por equipos,
    de principio a fin.
  - Anote lo que confundió a alguien: ______________________________

---

## 2. El día del evento, antes de abrir

- [ ] El servidor responde: abra la dirección del panel y entre.
- [ ] Hay una copia de seguridad de hoy (la hace el servidor cada hora).
- [ ] En **Programa** están todas las etapas y concursos, en orden.
- [ ] En **En vivo**, la primera actividad aparece como **Siguiente**.
- [ ] La **Tabla pública** está abierta en la pantalla grande.
- [ ] En cada teléfono:
  - [ ] Tiene la última versión de la aplicación.
  - [ ] La sesión está iniciada y se desbloquea con la huella o el código.
  - [ ] NFC encendido; en «Registrar» dice «Acerque el chip de la camiseta».
  - [ ] Batería por encima de 80 %, con cargador o batería externa a mano.

## 3. Durante el evento

- **Iniciar y terminar** cada actividad en **En vivo**. Los teléfonos cambian
  solos; nadie tiene que tocar nada.
- **Un teléfono dice «Sin conexión»:** siga registrando. Todo se envía solo
  cuando vuelve la señal. No cierre sesión mientras diga «N por enviar».
- **Se registró la camiseta equivocada:** «Anular» en la tarjeta del
  registro, con el motivo. Los puestos de los demás no cambian.
- **Hay que sumar o quitar puntos a mano:** «Participantes» → «Puntos», con
  el motivo. Queda en el historial.
- **Se perdió un teléfono:** **Usuarios** → **Sesiones** → «Cerrar sesión» en
  ese teléfono. Deja de funcionar en segundos.
- **Algo se ve raro:** **Historial** muestra qué se hizo, quién y cuándo.

## 4. Al terminar

- [ ] Termine la última actividad en **En vivo**.
- [ ] Espere a que todos los teléfonos digan «Al día» (ninguno «por enviar»).
- [ ] En **Reportes**, «Descargar Excel del evento» y guárdelo en dos sitios.
- [ ] Imprima la tabla de iglesias desde **Reportes** si se va a anunciar.
- [ ] Pida la copia de seguridad final del servidor.
